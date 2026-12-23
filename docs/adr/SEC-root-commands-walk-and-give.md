# SEC-root-commands-walk-and-give: A command run as root reaches files only through the walk, refuses unsafe directories, gives the service user only what it made, and the mesh commands refuse root

- **Status:** 🟢 accepted
- **Date:** 2026-12-14
- **Deciders:** Project maintainer
- **Applies to:** the commands of the edge's program that run as root, give files to the service user `imedge`, or reach a file the operator names by path: `crates/imedge-node/src/main.rs`, `crates/imedge-node/src/no_follow.rs`, `crates/imedge-node/src/service_user.rs`, `crates/imedge-node/src/output.rs`, `crates/imedge-node/src/config.rs`, `crates/imedge-node/src/enrollment.rs`, `crates/imedge-node/src/certificates.rs`, `crates/imedge-node/src/hub_command.rs`, `crates/imedge-node/src/import_php.rs`, `crates/imedge-node/src/migrate_php.rs`, and `open_metric_stores_through` of `crates/imedge-node/src/composition.rs`; the source test of the gives in `crates/imedge-node/tests/architecture.rs`; the opening of a metric store and the writing of its inventory in `crates/imedge-adapter-rrd/` where the migration runs; and the private directory of a dump reader and its copy of a dump in `crates/imedge-adapter-php-hub/src/php_node.rs`

## Context

The specification names two actors that a command run as root must keep out.

- A compromised edge node running as its user `imedge`. Its boundary is what a command run as
  root gives that user. The node runs as `imedge` and renews its key and certificate of the hub
  link as that user ([API-hub-link-protocol](API-hub-link-protocol.md)). So a
  command run as root that writes these files must give them to `imedge`. It works in
  directories `imedge` may write to. While root runs, `imedge` may swap an entry there for a
  link, a hard link, or a directory of root's.
- A local user on a node. In a directory that every user may write to without the sticky bit,
  such as one of mode 0777, any local user may rename or replace an entry: between the walk and
  the read, or after the write. The owner of a directory, such as `/home/alice/pki` of mode 0755,
  may change its mode, and so rename or replace any entry in it. Example: `[hub-link]` names
  `/home/alice/pki/hub-ca.pem`. `alice` replaces the CA with her own after `trust --hub-link`
  wrote it. The node then trusts the hub link her CA signs.

Q-7 asks that a node key is readable by the process that uses it alone. A key written where
another user may swap it breaks that as well.

The commands of the edge's program that run as root reach files in three ways:

- `enroll` ([SEC-tokens-name-node-until-switch §5](SEC-tokens-name-node-until-switch.md)), `csr`,
  `certificate`, and `trust` with `--hub-link`, and `migrate-php`
  ([OPS-edges-switch-one-by-one](OPS-edges-switch-one-by-one.md)) write files and give them to
  `imedge`.
- `init`, `import-php`, and `migrate-php` write the configuration that `--output` names.
  `import-php` and the import step of `migrate-php` read the environment files of `--env-file`,
  by default `/etc/default/imedge` and `/etc/sysconfig/imedge`. The socket found there goes into
  the configuration written.
- `enroll`, `csr`, `certificate`, `trust`, `rpc`, `hub follow`, and `hub accept` read the
  configuration that `--config` names. `enroll`, `hub follow`, and `hub accept` rewrite it. The
  runbook of the switch has the operator run `hub follow` and `hub accept` as root where the file
  is root's. The configuration names the key, the certificates, and the socket the node uses.

`imedge csr`, `imedge certificate`, and `imedge trust` without `--hub-link` act on the files that
the section `[mesh]` names: the node's key and certificate of the PHP hub's CA, and the CAs the
peer links trust. `peer_links.rs` reaches them by path, through `write_new` and `replace` of
`certificates.rs`. The manual runs these commands as `imedge`, with `runuser -u imedge --`, so
that the key stays readable to the service.

The sticky bit keeps an entry of another owner in place
([inode(7)](https://man7.org/linux/man-pages/man7/inode.7.html)): only the owner of the entry,
the owner of the directory, or root may rename or remove it. `/tmp` has the mode 1777 for this
reason. The hub's check of its socket's directory, `directory_kept` of
`crates/imedge-hub/src/local_socket.rs`, refuses the same mode
([API-mysql-hub-serves-local-socket](API-mysql-hub-serves-local-socket.md)). A group that may
write to a directory is a group the operator chose. The walk cannot tell whether its members are
trusted.

`import-php` has no service user. The PHP node's home, `/var/lib/imedge`, is the user `imedge`'s.
The owner of the home already controls everything in it. A user who owns a directory above the
home could replace the home with one of their own.

No test runs as real root: a test binary run as root would leave root's files in the shared
target directory. The tests let the test's user, or other uids, stand for root and the service
user. A test that asserts a give tells it by a second group of the test's user. In a test the
system's directories, `/` and `/tmp`, stay the system's root's. So the walk reads root's
directories by the owner of `/`, and no uid is compared with 0 outside one function.

## Decision

We will have the commands of the edge's program reach each file they write, give, or read as
root, and each file the operator names by path, through the one walk of
`crates/imedge-node/src/no_follow.rs`, which follows no link, refuses a directory another user
may take over, decides on the descriptor it opened, and gives the service user only what it
made, while the commands of the PHP mesh refuse to run as root.

**The walk and what it reaches**

1. **The walk's module.** `crates/imedge-node/src/no_follow.rs` must hold the walk and every
   give of the commands of clause 2. This ADR calls it the walk's module.
   - The calls that set the group of the file of `--output`, and the owner and the mode of a
     replaced file, must stand in the walk's module too.
2. **The commands that give.**
   - The commands `enroll`, `csr`, `certificate`, and `trust` with `--hub-link`, and
     `migrate-php`, must give through the walk.
   - Any later command of the edge's program that runs as root and writes for the service user
     must give through the same walk.
   - No command may give a file to the service user by any other way.
3. **The files named by path.** The commands must reach these files through the walk as well:
   - the configuration that `--output` names, which `init`, `import-php`, and `migrate-php`
     write;
   - the configuration that `--config` names, which `hub follow` and `hub accept` read and
     replace, and which the commands of clause 19 read;
   - the environment files that `--env-file` names, which `import-php` and the import step of
     `migrate-php` read.
4. **The walk.** The walk must open each directory from `/` to the file's directory by itself,
   with `O_NOFOLLOW`.
   - It must follow no link on the way or in the file's place, whoever runs the command.
   - It must refuse a `..` on the way.
   - It must decide on the descriptor it opened.
   - Where the command runs as root, each directory, the file's own included, must pass
     clauses 8 and 9.
5. **The directories the walk makes.**
   - The walk must make a missing directory only where its caller asks it to. Its caller must
     name the mode, 0755 by default.
   - The walk must set that mode, whatever the umask, only on a directory it made in this run.
     Its `mkdirat` must have succeeded, and the descriptor it then opened must show the
     directory root's and empty. This is the one exception to clause 14.
   - A directory that existed must keep its mode, on the way and elsewhere.
   - A walk that makes nothing must change no mode and no owner. This holds for each read
     through the walk's module and for the first pass of a command, which checks alone.
6. **Root, recognised once.**
   - `main.rs` must read the effective uid once per command and pass it down.
   - One function, `service_user::given_as`, must compare that uid with 0. It must return the
     service user where the uid is 0, and none otherwise.
   - Where that function returns none, the command must give nothing. It must start no helper as
     another user.
   - Where that function returns none, `migrate-php` must still check the access that the user
     of `--owner` needs to each directory. It must refuse before it writes, naming the directory.
   - The walk must take the uid that `main.rs` passed as the uid of root. It must compare an
     owner with that uid, never with a literal 0. Where the command runs as another user, that
     uid is the user's own.
   - No code of `crates/imedge-node/src/` but `main.rs` may read the effective uid.
   - No code of `crates/imedge-node/src/` but `given_as` may compare a uid with 0.
   - A test must pass the uid of root as an argument. The path that root runs must carry no hook
     for tests. A test lets the test's user, or uids other than its own, stand for root and the
     service user.

**The refusals**

7. **What the command refuses.**
   - The command must refuse a link or a `..` on the way or in place of the entry.
   - The command must refuse a file with a second hard link.
   - The command must refuse an entry that is neither a regular file nor a directory.
   - The command must refuse an entry of a user that is neither root nor the service user.
   - The walk must not give a directory that it did not make and that holds an entry. The command
     must refuse such a directory where the service user cannot write to it.
   - The command must refuse an existing file it reads for the service user where root owns it.
     Its refusal must name the file and the `chown` that gives it.
   - The command must refuse before it writes, where it can know the refusal then. `enroll` must
     refuse before it sends the token.
8. **A directory every user may write to.**
   - The walk must refuse a directory whose mode lets others write (`S_IWOTH`) and that lacks
     the sticky bit (`S_ISVTX`).
   - The walk must pass a directory with the sticky bit, such as `/tmp` of mode 1777.
   - The walk must pass a directory that its group may write to, whatever that group is.
   - The walk must decide on the mode that `fstat` reads from the descriptor it opened. No
     decision may rest on a name.
   - The refusal must name the directory. It must name what the operator does: `chmod o-w` on
     it, or `chmod +t` where every user must write to it.
9. **A directory of a third user.**
   - The walk must refuse a directory whose owner is none of these: root, the uid that `main.rs`
     passed down as root's (clause 6); the owner of `/`, which is root on a host; the user the
     walk trusts there, as clause 11 names it.
   - The walk must decide on the owner that `fstat` reads from the descriptor it opened. The
     owner of `/` is read from `/`, which only root may replace.
   - The refusal must name the directory and its owner. It must first tell the operator to name
     a path whose directories root or the trusted user owns.
   - It may offer to give the directory to the service user, where the directory serves the
     command alone.
   - It must not tell the operator to give the directory to root: the directory may be a user's
     home, such as `/home/alice`.
   - Where `import-php` refuses a directory outside `--home`, the refusal must say that the
     import trusts root alone there. It must then tell the
     operator to name a `--home` whose directories above it root owns. It must tell the operator
     to keep what the import reads outside `--home` in directories of root's.
10. **Where.** Clauses 8 and 9 hold on each of these directories, in both passes:
    - each directory from `/` to the directory of a file that the command writes or gives, that
      directory included;
    - each directory of rrdcached that the walk opens below a metric store;
    - the base of a dump reader's private directory, and each directory on the way to it;
    - each directory on the way to a metric store that the migration opens, and the store itself;
    - each directory the migration and the import open from `/` to a file of the PHP node they
      read, that directory included;
    - each directory they open from `/` to a directory of the PHP node they list, that one
      included.
    - The import's directories are those of `import-php` and of the import step of `migrate-php`.
      The migration and `import-php` read them before they write anything.
    - The rules hold in the first pass of a command, which checks alone. The command must refuse
      there before it writes, where the directory exists then.
    - They hold in the second pass, on the descriptor it writes through, whatever the first pass
      found.
11. **The user a walk trusts.**
    - `enroll`, `csr`, `certificate`, and `trust` with `--hub-link` trust the service user
      `imedge` that `owner_as` of `main.rs` names, in each directory.
    - The commands of clause 19, `hub follow` and `hub accept` among them, trust `imedge`, as
      `owner_as` names it, on the way to `--config`.
    - `init` trusts `imedge`, as `owner_as` names it, on the way to `--output`. It looks that user
      up only where `--output` names a file.
    - `migrate-php` trusts the user of `--owner`, in each directory, for its writes and for its
      reads, the import step, `--output`, and `--env-file` included.
    - `import-php` trusts the owner of its `--home` directory, from `--home` down alone, for its
      reads, `--output`, and `--env-file`. Above `--home`, and anywhere outside it, it trusts no
      user but root.
    - `import_node` of `main.rs` must read that owner and the home's device and inode from the
      descriptor of `--home`, through a walk that follows no link. It must pass them through
      `given_as`.
    - Each read of the import then walks from `/` again. It trusts the owner of the home from the
      directory whose descriptor shows that device and inode down.
    - For `enroll`, `csr`, `certificate`, `trust`, and `rpc`, `main.rs` must look `imedge` up
      only where the command runs as root. Where the command runs as another user, it must look
      up no user. The walk then checks no owner and no mode.
12. **Who.** Clauses 8 and 9 hold where the command runs as root (clause 6).
    - They hold where the walk has a service user to give to.
    - They hold in the reads of the migration and of the import as well, which give nothing.
    - `import-php` names no service user. `main.rs` must pass it the result of `given_as`, which
      carries what clause 11 reads of `--home`. That result marks a run as root alone.
    - The walk of `import-php` must give nothing, and it carries no service user. It is a walk of
      reads alone (`Walker::reading_from`).
    - A command run as another user writes as that user. Clauses 8 and 9 do not hold for it.

**The give**

13. **What the walk gives.**
    - The command must write each file it gives through a directory the walk opened.
    - The walk must give a file the command made in this run through a directory the walk
      opened. It must give it on the descriptor that made it, before a byte is written.
    - The walk must give the directory of such a file where the descriptor the walk opened shows
      it root's and empty. This holds for a directory the walk made and for one it found.
    - A directory the walk made keeps the mode of clause 5. A directory the walk found keeps its
      own mode, and only its owner changes.
    - An empty directory of root's in the file's place that every user may write to without the
      sticky bit must be refused by clause 8, not given. Its mode and owner must stay as they
      are.
    - The walk must give nothing else, but the inventory of a metric store by clause 15.
    - A directory further out that the walk made must stay root's, of the mode of clause 5.
    - An existing file must stay its owner's.
14. **The descriptor.**
    - Each give, change of mode, and read for the service user must decide on a descriptor. It
      must be the one the walk opened, or one opened through it.
    - No such decision may rest on a name or on the result of an earlier call by that name. The
      mode of a directory the walk made is the one exception, by clause 5.
    - No such decision may rest on a check of an earlier pass.
    - The command must check the service user's access to a directory on the descriptor it writes
      through. It must check it there whatever an earlier pass found.
    - The command must read a file for the service user as what it must be before it uses it. A
      key must parse as a key.
15. **The migration.**
    - The migration must give through the walk. It must give nothing by path after the write.
    - The migration must make the node's key, certificate, and CA certificate and the state store
      through the walk, and give each by clause 13.
    - The migration must make the directories of rrdcached through the walk, and give each by
      clause 13.
    - The RRD adapter must open the metric store through the descriptor the walk opened. It must
      write the inventory through that descriptor.
    - The migration must give each inventory on a descriptor opened through the store's
      descriptor. It must refuse it by the first four items of clause 7.
    - `RrdMetricStores::open_through` takes each store's path and the descriptor the walk opened
      for it. The adapter must open each store and its inventory through that descriptor.
    - `open_metric_stores_through` of `composition.rs`, beside `open_metric_stores`, must be
      called by the migration alone. It must pass the descriptors to `open_through`.
    - `RrdMetricStores::open` and `open_metric_stores` must stay as they are. The node's start
      and the hub's `icinga.rs` call them and open each store by its path.
16. **The dump reader.**
    - The port `NodeFiles` of `php_node.rs` has a method `private_dir`. It returns a private
      directory under the temporary directory and the empty file of the copy in it. Its default
      returns none.
    - The migration's implementation must have the walk make the directory under a new name, of
      mode 0700, and the file in it, of mode 0600. It must refuse a name that exists and try
      another. It must give both by clause 13 before a byte is written.
    - Where the port returns a directory, the dump reader must write the copy through the file's
      descriptor, make no directory, and give nothing.
    - Where the port returns none, the dump reader must make its private directory by path, and
      must give nothing. It must refuse a port that names a user for the Redis server and
      returns no directory.
    - `Following` of `php_node.rs` keeps the default. A test's port that names a user must return
      a directory of its own making.

**The configuration**

17. **A new file of `--output`.** The command must write the file of `--output` new, through the
    directory the walk opened.
    - It must refuse an entry that exists, a link among them.
    - The file must stay the command's own user's, of mode 0640, with the group of `--group`.
    - The command must not follow a link in the file's place. `O_EXCL` refuses one.
    - The command must remove a file it made and failed to write whole.
18. **The check first.** `migrate-php` must refuse the path of `--output` before it writes
    anything, where an entry stands there or the walk refuses a directory.
19. **The read of the configuration.** `hub follow`, `hub accept`, `enroll`, `csr`,
    `certificate`, `trust`, and `rpc` without `--socket` must read the configuration of
    `--config` through `no_follow::read_named` before they act on it.
    - The read must refuse a link on the way or in the file's place, whoever runs the command.
    - It must refuse an entry that is no regular file, a file with a second hard link, and a file
      of more than 1 MiB, and act on none of it.
    - For `hub follow` and `hub accept`, the read must name a link it refuses. It must tell the
      operator to name the file the link leads to.
    - `enroll` must read it before it sends the token. `csr`, `certificate`, and `trust` must read
      it before they write anything. `rpc` must read it before it connects to a socket.
    - `rpc` with `--socket` must read no configuration and look up no user.
20. **A replaced configuration.** `hub follow` and `hub accept` must replace the configuration,
    and `enroll` must write the section `[hub-link]` into it, through `no_follow::replace_named`,
    in the directory the walk opened.
    - The command must write a new file beside it, of a name this run alone uses.
    - The new file must carry the old file's owner, group, and permission bits. It must carry no
      setuid, setgid, or sticky bit.
    - The command must rename it over the old file in that directory, and sync the directory.
    - It must refuse a link in the file's place. `hub follow` and `hub accept` must name the link,
      and tell the operator to name the file the link leads to.
    - `enroll` must read the text it extends through the walk. It must read the result through
      the walk. Where the result does not load, it must put the old text back through
      `no_follow::replace_named`.
    - `enroll` must not write the configuration through `durable` of `enrollment.rs`.

**The mesh commands**

21. **The refusal as root.** Where `imedge csr`, `imedge certificate`, or `imedge trust` without
    `--hub-link` runs as root, `main.rs` must refuse it.
    - The refusal must come before the command reads the configuration, looks up a user, or
      writes anything.
    - The message must name `runuser -u imedge` and the command.
    - `main.rs` must decide that the command runs as root through `service_user::given_as`, with
      the effective uid it read (clause 6).
22. **Another user.** Where one of these commands runs as another user than root, it must go on
    as before. It reads the configuration through the walk (clause 19), and looks up no user.

**Out of scope:**

- the hub's program `imedge-hub`, its user `imedge-hub`, and its files;
- the sockets of rrdcached and of the Redis server, which the migration reaches by path:
  [SEC-helper-sockets-guarded](SEC-helper-sockets-guarded.md) decides them;
- the socket of `rpc --socket`, which the command connects to and does not write;
- a command run as another user than root, which writes as that user: clauses 8 and 9 do not
  hold for it, and it gives nothing, while clause 4 still has it follow no link;
- the paths by which `csr`, `certificate`, and `trust` without `--hub-link` reach the files of
  `[mesh]` as another user than root, who writes them with that user's rights alone, in
  `crates/imedge-node/src/peer_links.rs` and `crates/imedge-node/src/certificates.rs`;
- `migrate-php`, which writes the files of `[mesh]` as clauses 13 and 15 decide;
- a directory that a group may write to, which clause 8 keeps allowed;
- a directory that the service user may write to: clauses 7 and 13 decide that boundary;
- the owner of a file the walk reads as root, such as a file of the PHP node. The owner of its
  directory decides who may replace it. Clauses 7 and 13 decide the files the walk gives and the
  keys it reads;
- how a command names the service user: `owner_as` reads `imedge` from `/etc/passwd` and
  `/etc/group`, and `migrate-php` takes `--owner` and `--group`;
- `imedge run`, which the unit starts as the service user `imedge`, and which reads the
  configuration by path, and the reload of the running node in `crates/imedge-node/src/hubs.rs`,
  which reads it as that user;
- `durable` for the files of the renewal in `crates/imedge-node/src/renewal.rs`, which the node
  writes as the service user;
- the comparison of the files of `[hub-link]` with those of `[mesh]` in `enroll`, which resolves
  both by path and writes nothing;
- a run of the tests as real root.

## Latitude

None.

## Alternatives considered

- **Keep the accesses by path, since the operator names the paths.** Not chosen: the
  configuration names the key, the certificates, and the socket that a command run as root acts
  on, and root would write a key of `[mesh]` where a link leads. Likewise for a directory of a
  third user on the way: the operator's choice of path does not keep that user out.
- **Refuse only a directory every user may write to on the way, by path.** Rejected: a name may
  be swapped after a check by path, and a link on the way stays followed.
- **Decide on a `stat` of the path.** Rejected: a name may be swapped after the walk opened it.
- **Keep following the link at the path of `hub follow` and `hub accept`.** Rejected: the link may
  lead to a file the operator did not name.
- **Read the configuration of `hub follow` and `hub accept` by path, and walk only to replace
  it.** Rejected: root then follows a link to read the file, and connects to the socket that text
  names, before the replace refuses.
- **Hold the walk for a command run as root alone, and keep the paths for another user.**
  Rejected: two code paths for one write or one read drift.
- **Look the service user up for every user.** Not chosen: a command run as another user than
  root gives nothing and checks no owner, so the lookup decides nothing there.
- **Trust the hub's user `imedge-hub` for `hub follow` and `hub accept`.** Rejected: these
  commands are the edge's, and the hub's user does not exist on an edge-only host.
- **Trust root alone for `init`.** Rejected: `init` writes the configuration of the service
  `imedge`, as `enroll` changes it, and `enroll` trusts the service user.
- **Keep `durable` for the configuration, and give the file its old owner and group after the
  rename.** Not chosen: the file stands under its name with the wrong owner until then, and the
  give stands outside the walk's module.
- **Keep the calls that keep the owner and the mode in `main.rs` and `hub_command.rs`.** Not
  chosen: every give and change of mode stands in the walk's module.
- **Check the new text of `enroll` before the write, and drop the restore.** Not chosen: the
  maintainer keeps the restore where the result read back does not load.
- **Reach the files of `[mesh]` through the walk, trusting `imedge` beside root.** Not chosen: it
  adds a walk for commands that the manual already runs as `imedge`, and gives files to that user
  that it then owns anyway.
- **Refuse group write too, where the group is not the service user's.** Rejected: the operator
  chose the group.
- **Refuse a directory of a third user only in the file's place.** Rejected: its owner may rename
  a directory on the way, and so the file below it, just as well.
- **Refuse in the second pass alone.** Rejected: a command refuses before it writes where it can
  know the refusal then. `enroll` must refuse before it sends the token.
- **Hold the directory rules for a command run as another user, too.** Not chosen: such a command
  writes as its own user, so a swap gains no right of root's.
- **Leave the migration's reads of the PHP node's files out, since they give nothing.** Rejected:
  a local user could swap the PHP node's CA certificate, and the node would then trust the CA the
  migration read.
- **Leave the reads of the import out, `import-php` and the migration's import step.** Rejected:
  the migration's import reads `node.json` and the features' settings as root, as `import-php`
  does, and a directory of a truly third user on the way to them stays refused.
- **Hold the rule for the import with root alone as the second user.** Rejected: the PHP node's
  home, `/var/lib/imedge`, is the user `imedge`'s, and the documented `imedge import-php --home
  /var/lib/imedge` run as root would be refused.
- **Trust the owner of `--home` in each directory of the import's walks.** Rejected: a user who
  owns a directory above the home could replace the home with one of their own, and so become the
  owner the import trusts.
- **Give `import-php` an `--owner` as `migrate-php` has.** Not chosen: the owner of the home is
  the user that already controls the files the import reads.
- **Mark a run as root for `import-php` by the service user `imedge` that `owner_as` reads.** Not
  chosen: `import-php` would then need that user to exist, though it gives nothing.
- **Compare with the literal 0 inside the walk, or compare a directory's owner with 0 for root.**
  Rejected: a test cannot reach that clause, and the stand-in for root differs from one
  comparison to the next. The one comparison stays in `given_as`, and the owner of `/` is root
  wherever the command runs as root.
- **A hook in the walk, so that a test swaps an entry between the open and the give.** Rejected:
  it widens a security path for tests alone. A review checks the descriptor instead.
- **Keep two mechanisms: the enrollment gives on the descriptor, the migration by path
  afterwards.** Rejected: the give by path reopens each parent, so a swap between the write and
  the give decides what root gives.
- **The migration keeps its own walk.** Rejected: two walks drift, as a give on the flag of a
  `mkdirat` showed.
- **Give an existing file of root's once it reads as what it must be.** Rejected: the give is
  limited to what the walk made in this run and an empty directory of root's. A key of root's
  arises only from an older release or by hand. A `chown` by the operator ends it.
- **Give a directory of root's that holds files, where the service user cannot write to it.**
  Rejected: it would give the service user files of root's.
- **Give an existing empty directory of root's only where the walk found it missing.** Rejected:
  the descriptor decides, not an earlier pass.
- **Set the mode 0755 on any directory the walk opens that is root's and empty.** Rejected: it
  would change the mode of a directory that existed, such as an empty `/tmp` of mode 1777 on a
  tmpfs, or a directory of mode 0750 that an operator gave to `imedge`'s group. A read through the
  walk would change modes as well.
- **Give an existing empty directory of root's the mode 0755.** Rejected: the operator's mode
  stands, and only the owner changes.
- **Give an empty directory of root's that every user may write to, and narrow its mode to drop
  `o+w`.** Rejected: the walk changes no mode of a directory that existed, and the operator's mode
  stands. Clause 13 refuses it instead.
- **The RRD adapter keeps opening the metric store by path, and the migration gives the inventory
  afterwards through the walk.** Not chosen: root would still write into a directory that a link
  swapped in after the walk may name.
- **The RRD adapter gives its inventory itself, on the descriptor that made it.** Not chosen: a
  second place that gives, in another crate, against the one walk's module.
- **The migration writes no inventory as root, and the node takes the adopted entries over at its
  first start as the service user.** Not chosen: it moves the take-over of RRD files into the
  node's start, for one file.
- **Change `RrdMetricStores::open` to take descriptors.** Not chosen: the hub's `icinga.rs` calls
  it too, and needs none.
- **The dump reader keeps its private directory and gives it in its own crate.** Rejected: the
  directory is made by path and reopened by path, and the copy is given after it was written.
- **Make the private directory of a dump reader of mode 0755.** Rejected: the directory holds a
  copy of a dump, and stays of mode 0700.
- **Run the tests as real root.** Not chosen: a test binary run as root leaves root's files in the
  shared target directory.
- **Keep each rule as a small ADR beside the give, or fold one into another by a superseding
  ADR.** Each rule was first taken as a small ADR of its own, and the later ones narrowed the
  earlier. They left each other's text stale, so this ADR states them as one.

## Sources / Prior art

- [openat(2)](https://man7.org/linux/man-pages/man2/openat.2.html): `O_NOFOLLOW`, `O_EXCL`, and a
  path relative to a directory descriptor;
  [open(2)](https://man7.org/linux/man-pages/man2/open.2.html), `O_NOFOLLOW`.
- [rename(2)](https://man7.org/linux/man-pages/man2/rename.2.html): `renameat` replaces a link at
  its target and follows none; the owner of a directory may change its mode and so its entries.
- [inode(7)](https://man7.org/linux/man-pages/man7/inode.7.html): the sticky bit of a directory
  limits rename and unlink to the owner of the entry or of the directory, and to root.
- [fstat(2)](https://man7.org/linux/man-pages/man2/fstat.2.html) and
  [fchown(2)](https://man7.org/linux/man-pages/man2/fchown.2.html): a call on a descriptor reads
  or acts on the inode the descriptor names, whatever the name names since.
- `directory_kept` of `crates/imedge-hub/src/local_socket.rs`, which refuses the same mode for
  the hub's socket.
- CWE-59, improper link resolution before file access; CWE-367, time-of-check time-of-use race;
  CWE-379, creation of a temporary file in a directory with insecure permissions.

## Consequences

- Positive: Q-7 holds against the actor `imedge`. A key is given on the descriptor that made it,
  before a byte is written, so no other user reads it on the way.
- Positive: a local user on a node cannot lead a file that a command run as root writes, gives,
  or reads elsewhere, nor replace it through a directory every user may write to or a directory
  of their own.
- Positive: the specification's boundary of the actor `imedge` rests on one rule in one module,
  which tests and a review decide. Every give and change of mode of the edge's program stands
  there, and the source test passes no exception.
- Positive: the walk's comparisons with root take a uid, so a test reaches each clause.
- Positive: Q-2 holds. The walk reads the descriptor through `nix`, which the edge already
  builds, and adds no dependency.
- Positive: `enroll` run as root keeps the owner, the group, and the mode of `node.toml`, so the
  service still reads it.
- Positive: root no longer writes the files of `[mesh]` by path, and the three mesh commands run
  as root no longer need the user `imedge` to exist.
- Negative / trade-offs: an operator whose key of the hub link is root's, from an older release
  or made by hand, must `chown` it before `csr --hub-link` or `enroll` runs as root.
- Negative / trade-offs: an operator who keeps the files of the hub link, the PKI, or a metric
  store below a directory of mode 0777, or below a directory of another user such as a home
  directory, must run `chmod o-w`, `chmod +t`, or `chown`, or move them, before the command runs
  as root.
- Negative / trade-offs: a directory that a group may write to stays allowed. Its members may
  replace a file there.
- Negative / trade-offs: an operator who keeps `/etc/imedge/node.toml` as a link, or names
  `--output` or `--env-file` through a link, must name the real path.
- Negative / trade-offs: run as root, `init`, `hub follow`, `hub accept`, `enroll`, `csr`,
  `certificate`, and `trust` with `--hub-link`, and `rpc` without `--socket` read `/etc/passwd`
  and `/etc/group` for `imedge`, and refuse where it is missing. `init` reads them only where
  `--output` names a file.
- Negative / trade-offs: `import-php` run as root trusts the owner of `--home` from the home
  down. A home of a user other than `imedge` is read as that user's. Its directories above the
  home, and a metric store or an environment file it reads outside `--home`, must lie in
  directories of root's alone, even where `imedge` owns them. `migrate-php` trusts the user of
  `--owner` there.
- Negative / trade-offs: in a user namespace over the host's root file system, `/` reads as the
  overflow uid. Every directory of a user the namespace does not map then passes as root's.
- Negative / trade-offs: `migrate-php` run as another user than root gives nothing to its
  `--owner`. Its files stay the command's user's.
- Negative / trade-offs: an operator who ran `csr`, `certificate`, or `trust` without
  `--hub-link` as root must run them as `imedge`, as the manual shows. A run as root changes
  nothing and names the command to run instead.
- Negative / trade-offs: the RRD adapter takes a descriptor of the metric store where the
  migration opens it, besides its path. The port `NodeFiles` of `imedge-adapter-php-hub` carries
  the private directory of a dump reader.
- Negative / trade-offs: no test decides that a give reads the descriptor the walk opened. A
  review must. The swap of a directory between the `mkdirat` and the open stays untested. A test
  covers each side of clause 5 on its own: a directory the walk made gets its mode, and one that
  existed keeps it. A directory swapped in after the `mkdirat` gets the mode only where it is
  root's and empty, so it holds nothing of root's.
- Follow-ups: none.

## Enforcement

Tests cite this ADR with `Verifies:`. The tests of the walk pass the uid of root as an argument.

- A test that asserts a give lets the test's user stand for root and for the service user. It
  tells the give by a second group of the test's user. A user that is not root may change a
  file's group to such a group alone.
- A test in which the owner of an existing entry decides must pass distinct uids for root and
  for the service user. The test's user then stands for the one whose entry the test makes, or
  for the third user.

The source tests of `crates/imedge-node/tests/architecture.rs`,
`only_main_reads_the_effective_uid_and_only_the_walk_gives` and
`a_read_of_the_effective_uid_or_a_give_outside_their_place_is_found`, read
`crates/imedge-node/src/` without its test modules. They must fail on a call of `geteuid` or
`Uid::effective` outside `main.rs`, and on a call of `fchown`, `fchownat`, `chown`, `lchown`,
`fchmod`, `fchmodat`, or `set_permissions` outside the walk's module. They must pass no call by
name outside the walk's module.

Tests of `crates/imedge-node/src/no_follow.rs` must assert:

- `a_directory_the_walk_made_is_given_and_one_further_out_stays_roots`;
- `a_directory_the_walk_made_gets_the_mode_its_caller_names_whatever_the_umask`;
- `an_empty_directory_of_roots_in_place_of_a_missing_one_is_given_and_keeps_its_mode`;
- `an_empty_directory_of_roots_that_the_first_pass_found_is_given_and_keeps_its_mode`;
- `an_empty_directory_of_roots_further_out_keeps_its_mode_and_stays_roots`;
- `a_walk_that_makes_nothing_and_the_first_pass_change_no_mode_and_no_owner`;
- `a_directory_of_roots_that_holds_a_file_put_in_place_between_the_passes_is_not_given`;
- `an_empty_directory_of_the_test_user_is_not_roots_where_another_uid_is_roots`;
- `a_directory_swapped_between_the_passes_for_one_the_service_user_cannot_write_to_is_refused`;
- `a_link_or_a_parent_step_on_the_way_or_in_place_of_the_entry_is_refused`;
- `a_second_hard_link_an_entry_neither_file_nor_directory_and_one_of_a_third_user_are_refused`;
- `a_file_that_is_no_key_is_not_given_and_stays_its_owners`;
- `a_key_of_the_uid_passed_as_roots_is_refused_naming_the_chown_and_stays_its_owners`;
- `a_key_of_the_service_users_is_read_and_stays_its_owners`;
- `a_missing_directory_that_a_walk_giving_nothing_would_make_for_another_user_is_refused_first`;
- `a_directory_every_user_may_write_to_without_the_sticky_bit_is_refused_on_the_way_and_in_place`:
  the first pass refuses such a directory on the way and in the file's place. It names the
  directory and the `chmod`, and makes nothing. The test puts an empty directory of root's of
  mode 0777 in the file's place between the passes. The second pass refuses it, and it keeps its
  owner and mode. A directory of mode 1777 and one of mode 0775 pass;
- `the_directories_below_a_walk_are_refused_where_every_user_may_write_to_them` and
  `the_directories_below_a_walk_are_refused_where_a_third_user_owns_them`: `open_directory_at`,
  with and without making, and `make_private` refuse such a directory;
- `a_walk_that_gives_nothing_passes_a_directory_every_user_may_write_to`: a command run as
  another user passes such a directory;
- `a_read_for_a_command_run_as_root_refuses_a_directory_every_user_may_write_to`: `read_file`
  and `list` refuse such a directory on the way and in place where the command runs as root. They
  pass it otherwise, and pass a directory of mode 1777;
- `a_directory_of_a_third_user_is_refused_on_the_way_and_in_place`: the first pass refuses such a
  directory on the way and in the file's place, naming it, its owner, and the remedy. The second
  pass refuses it and makes nothing below it. `/tmp`, of the owner of `/`, passes;
- `a_read_for_a_command_run_as_root_refuses_a_directory_of_a_third_user`: `read_file` and `list`
  refuse such a directory. They pass it where its owner is the walk's root or its service user.
  They pass it where the walk is of a command run as another user;
- `a_file_named_by_path_is_written_new_through_the_walk`: the file gets the group named. An
  existing file, a link in its place, and a link on the way are refused, and nothing lands where
  a link leads. A file made and not given its group is removed. Run as root, a directory of mode
  0777 and one of a third user are refused;
- `a_new_file_named_by_path_is_checked_before_anything_is_written`: the check refuses an existing
  file, a link, and a directory of a third user, and writes nothing;
- `a_file_named_by_path_is_replaced_through_the_walk`: the new file keeps the old owner, group,
  and permission bits, and drops a setgid bit, under a new inode, and no staged file stays. A
  link in place and on the way are refused. Run as root, a directory of mode 0777 and one of a
  third user are refused;
- `a_file_named_by_path_is_read_through_the_walk_up_to_its_bound`: the read refuses a file longer
  than its bound and reads one of that length whole. It refuses a link, naming the file to name
  instead.

Tests of `crates/imedge-node/src/main.rs`:

- `the_files_of_a_command_run_as_root_go_to_the_service_user` must assert that `migrate-php`
  gives nothing where the uid is not 0.
- `import_php_as_root_refuses_a_directory_every_user_may_write_to_and_writes_nothing` must pass
  the effective uid 0 to `import_node`. It must assert that a `.imedge/feature` of mode 0777 is
  refused and that no configuration is written. It must assert that a run as another user
  writes it.
- `import_php_as_root_reads_a_home_of_its_owner_and_refuses_a_directory_of_a_third_user` must
  pass the effective uid 0 to `import_node` with a home of the test's user in a directory of
  root's. It must assert that the import writes the configuration, and that `import` that trusts
  another service user refuses the home's directory.
- `import_php_as_root_refuses_a_home_below_a_directory_root_does_not_own` must pass the
  effective uid 0 with a home of the test's user below a directory of the test's user. It must
  assert that the import refuses that directory, naming it, and writes no configuration.
- `import_php_as_root_refuses_a_metric_store_outside_the_home_root_does_not_own` must pass the
  effective uid 0 with a registered metric store of the test's user outside the home. It must
  assert that the import refuses the store, naming it as lying outside `--home`, and writes no
  configuration.
- `import_php_reads_no_env_file_through_a_link_or_a_directory_it_does_not_trust` must pass the
  effective uid 0. It must assert that the import refuses an environment file outside `--home`
  in a directory of the test's user, and in a directory of mode 0777. It must assert that a link
  in the file's place is refused for any user.
- `the_output_is_written_through_the_walk_and_refused_where_root_does_not_trust_it` must pass the
  effective uid 0. It must assert the refusals of `--output` for a service user and for
  `import-php`, and that nothing is written. It must assert the mode 0640 and the group of
  `--group` of the file written.
- `init_as_root_trusts_the_service_user_on_the_way_to_its_output` must assert that `init` run as
  root trusts `imedge` where `--output` names a file, and reads no table otherwise.
- `hub_follow_and_accept_as_root_trust_the_service_user_imedge` must pass the effective uid 0 and
  a table that makes another uid `imedge`. It must assert that both commands refuse the
  directory of the test's user that holds `--config`.
- `the_commands_that_read_the_configuration_as_root_trust_the_service_user_imedge` must pass the
  effective uid 0 and a table that makes another uid `imedge`. It must assert that `csr`,
  `certificate`, and `trust` with `--hub-link`, and `rpc`, refuse the directory of the test's user
  that holds `--config`. It must assert that no table is read for another uid, and for `rpc` with
  `--socket`.
- `the_commands_that_read_the_configuration_as_root_name_why_they_need_imedge` cites this ADR as
  well.
- `the_commands_of_the_php_mesh_refuse_to_run_as_root` must pass the effective uid 0. It must
  assert that `csr`, `certificate`, and `trust` without `--hub-link` refuse with the message that
  names `runuser -u imedge`. It must pass a reader of `/etc/passwd` that panics and a link at
  `--config`, so that the test fails where the command reads either. It must assert that the same
  commands run as another uid read the configuration, and refuse the link.

Tests of `crates/imedge-node/src/migrate_php.rs`:

- `a_metric_store_every_user_may_write_to_is_refused_before_the_migration_writes` must assert
  that `ready_store` refuses such a store and such a directory on the way to it, in both passes,
  and makes nothing.
- `the_walk_gives_a_dump_readers_private_directory_and_its_empty_copy` must assert that the walk
  gives the file of a dump reader's copy and its private directory, of mode 0700. The file must
  be given while it is still empty. A name that exists must be refused and another taken.
- `redis_runs_as_the_service_user_only_where_the_migration_gives`,
  `a_missing_directory_of_rrdcached_that_a_migration_by_another_user_would_make_is_refused_first`,
  and `a_store_is_readied_for_its_rrdcached_as_the_service_user` cite this ADR as well.

Tests of `crates/imedge-node/src/enrollment.rs`:

- `the_rewritten_configuration_keeps_its_group_and_mode_and_refuses_a_link` must assert that the
  rewrite keeps the group and the mode of the file, and refuses a link in its place.
- `the_added_section_names_the_hub_and_the_files_and_keeps_the_rest` must assert that the
  restore keeps the old text, group, and mode.
- `the_enrollment_gives_no_pending_file_that_is_no_key` cites this ADR as well.

The test `the_file_is_replaced_with_its_owner_group_and_mode` of
`crates/imedge-node/src/hub_command.rs` must assert that a link in the file's place is refused.

Tests of `crates/imedge-node/tests/enroll.rs`:

- The tests that run the enrollment as root must cite this ADR:
  `an_enrollment_as_root_gives_its_files_to_the_service_user`,
  `an_enrollment_as_root_refuses_a_pending_key_of_a_third_user`,
  `an_enrollment_as_root_refuses_a_directory_the_service_user_cannot_write_to`,
  `an_enrollment_as_root_gives_each_directory_it_made_for_the_renewal`,
  `an_enrollment_as_root_refuses_a_way_the_service_user_cannot_enter`, and
  `a_directory_swapped_for_a_link_during_the_enrollment_leads_no_write_elsewhere`.
- In `an_enrollment_as_root_gives_its_files_to_the_service_user`, the pending key that an earlier
  run left must be refused, naming the `chown`, before the token is sent. That case passes the
  test's user as root and another uid as the service user. It must make the key's directory
  writable to that uid, through the test's group, so that the refusal is the key's. A second case
  passes another uid as root and the test's user as the service user. There the pending key is
  sent again.
- `an_enrollment_refuses_a_link_at_its_configuration_before_it_sends_the_token` must assert that
  the hub receives no request, and that nothing is written.
- `an_enrollment_as_root_refuses_a_configuration_in_a_directory_of_a_third_user` must assert the
  refusal of that directory, that the hub receives no request, and that the file stays.

Tests of `crates/imedge-node/tests/hub_link_certificates.rs`:

- The tests whose names hold `as_root` must cite this ADR:
  `csr_for_the_hub_link_as_root_gives_the_key_and_its_directory_to_the_service_user`,
  `certificate_and_trust_for_the_hub_link_as_root_give_their_files_to_the_service_user`,
  `the_hub_link_commands_as_root_refuse_a_directory_the_service_user_cannot_write_to`, and
  `csr_for_the_hub_link_as_root_refuses_a_file_that_is_no_key_and_keeps_its_owner`. The test of
  `csr` must assert that a key of root's is refused, not given.
- `trust_for_the_hub_link_as_root_refuses_a_directory_every_user_may_write_to` must assert that
  `trust --hub-link` refuses to write `hub-ca.pem` into a directory of mode 0777, naming it and
  the `chmod`, and writes nothing there. It must assert that the command writes it into one of
  mode 1777.
- `trust_for_the_hub_link_as_root_refuses_a_directory_of_a_third_user` must assert that
  `trust --hub-link` refuses to write `hub-ca.pem` below a directory of a third user, naming it,
  and writes nothing there.
- `csr_certificate_trust_and_rpc_refuse_a_link_at_their_configuration` must run each command with
  a link at `--config`. It must assert that `csr`, `certificate`, and `trust` write nothing, and
  that `rpc` connects to no socket.

Tests of `crates/imedge-node/tests/migrate_php.rs`:

- `the_migration_gives_what_it_wrote_to_the_service_user` must assert that each inventory, the
  key, the certificate, the CA certificate, and the state store are given.
- `a_migration_by_another_user_refuses_a_store_the_owner_cannot_write_to_before_any_write` must
  pass a uid other than 0. It must assert that `migrate-php` then refuses a metric store the user
  of `--owner` cannot write to, before it writes anything.
- `a_link_in_place_of_a_metric_store_is_refused_before_anything_is_written` must assert that a
  link in place of a metric store is refused before anything is written.
- `a_link_in_place_of_the_output_is_refused_before_the_migration_writes` must run the migration
  with a link in place of `--output`. It must assert that the migration refuses it and writes
  nothing.
- `a_swapped_ca_in_a_directory_every_user_may_write_to_is_refused_before_the_migration_writes`
  must run the migration as root. In one case the PHP node's directory of trusted CAs has the
  mode 0777 and holds a swapped CA. In another the directory of the node's key has the mode 0777,
  which the migration reads from and does not list. It must assert that the migration refuses
  each, naming the directory, and writes nothing.
- `a_feature_directory_every_user_may_write_to_is_refused_before_the_migration_writes` must run
  the migration as root with the PHP node's `.imedge/feature` of mode 0777. It must assert that
  the import step refuses it and that the migration writes nothing.
- `a_php_node_below_a_directory_of_a_third_user_is_refused_before_the_migration_writes` must run
  the migration as root with uids other than the test's own. It must assert that the migration
  refuses the PHP node's directory, naming it, and writes nothing.

The test `hub_follow_and_accept_write_through_the_walk_and_refuse_a_link_or_a_directory_others_own`
of `crates/imedge-node/tests/follow_and_accept.rs` must assert that `hub follow` refuses a link at
`--config` before it connects to the node's socket. It must assert that `hub follow` and
`hub accept` run as root refuse a directory of a third user, and that the file stays. It must
assert that `hub follow` writes the file where the walk passes it.

Tests of the RRD adapter and the dump reader:

- `a_store_opened_through_its_descriptor_writes_its_inventory_there` of
  `crates/imedge-adapter-rrd/tests/store.rs` opens a store's directory and then swaps its path for
  a link. It must assert that the store opened by that descriptor writes its inventory there.
- `a_fifo_in_place_of_the_inventory_is_refused_and_a_second_hard_link_keeps_its_content` of
  `crates/imedge-adapter-rrd/src/inventory.rs` cites this ADR as well.
- `a_reader_given_a_directory_copies_into_its_file_and_makes_none` of
  `crates/imedge-adapter-php-hub/tests/php_node.rs` gives the dump reader a port that returns a
  directory. It must assert that the reader writes its copy into the port's file, and makes no
  directory under the temporary directory.
- `a_reader_that_names_a_user_and_makes_no_directory_is_refused` of the same file must assert
  that a port that names a user and returns no directory is refused.

**Review point:** each give goes through the descriptor the walk opened. The reviewer of each
change of the walk's module must check every `fchown` and `fchmod` there against clause 14. A
test of it would swap an entry between the open and the give, and clause 6 forbids the hook that
needs. The reviewer must check that each directory the walk opens as root passes clauses 8 and 9
on its descriptor. The reviewer must also check that no comparison of a uid with 0 stands outside
`given_as`, and that the path root runs carries no hook for tests. The reviewer must check that
each new access of the edge's program to a path the operator names goes through the walk's
module.
