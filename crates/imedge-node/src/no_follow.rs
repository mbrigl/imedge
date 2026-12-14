//! The walk of the commands of the edge's program that run as root
//! (SEC-root-gives-what-it-made). It opens paths from `/` one directory at a time, none through a
//! link or a `..`: such a command runs in directories the service user owns, which could swap a
//! directory or a file for a link to one of root's while it runs, and opening each directory by
//! itself with `O_NOFOLLOW`, and the file below the last one, leads such a link nowhere. The
//! command reads, writes, and renames its files through the directory the walk opened ([`At`],
//! [`replace_at`], [`rename_at`]), so that a directory swapped for a link after it was opened
//! leads no write elsewhere.
//!
//! This module holds every give of such a command to the service user, and every change of mode.
//! The walk gives the service user only what it made in this run, and an empty directory of
//! root's, on the descriptor it opened, never by a name ([`Walker`]). It makes a missing
//! directory only where its caller asks it to, of the mode the caller names, and sets that mode,
//! whatever the umask, only on a directory it made in this run. A directory that existed keeps
//! its mode. Root is the uid that `main.rs` passed down, never a literal 0, so that a test passes
//! another.
//!
//! Where it gives, the walk refuses each directory it opens on the way to what it writes or
//! gives, and below it, that every user may write to without the sticky bit: any local user could
//! replace an entry there (SEC-root-refuses-world-writable-directories). It refuses one there,
//! too, that a user other than root and the service user owns, who could replace any entry in it
//! (SEC-root-refuses-third-user-directories). It reads the mode and the owner from the
//! descriptor it opened ([`Walker::may_write_below`]).
//!
//! The files the operator names by path, `--output`, the configuration of `hub follow` and `hub
//! accept`, and the files of `--env-file`, go through this walk too ([`write_new_named`],
//! [`replace_named`], [`read_file`]), with the user each command trusts ([`Walker::of`],
//! SEC-root-walks-named-paths).
//!
//! The Redis dumps read here are loaded by a `redis-server` that the migration runs as the
//! service user (`migrate_php`), not by root.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Write as _};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use nix::dir::Dir;
use nix::errno::Errno;
use nix::fcntl::{AtFlags, OFlag, openat, renameat};
use nix::sys::stat::{FileStat, Mode, SFlag, fchmod, fstat, fstatat, mkdirat, stat};
use nix::unistd::{UnlinkatFlags, fsync, unlinkat};

use crate::service_user::{Access, AsRoot, ServiceUser};

/// The names of `path`, made absolute, below `/`. A `..` would lead from a directory opened
/// without following a link to its real parent, wherever that lies, so it is refused.
pub(crate) fn names(path: &Path) -> Result<Vec<OsString>, String> {
    let absolute = std::path::absolute(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut names = Vec::new();
    for component in absolute.components() {
        match component {
            Component::RootDir => {}
            Component::Normal(name) => names.push(name.to_owned()),
            _ => {
                return Err(format!(
                    "{} holds '..'; the command follows no such path",
                    path.display()
                ));
            }
        }
    }
    if names.is_empty() {
        return Err(format!("{} names no file", path.display()));
    }
    Ok(names)
}

/// The mode of a directory the walk makes where its caller names none: its maker's, which others
/// may enter and read.
const DIRECTORY_MODE: u32 = 0o755;

/// The flags of a directory the walk opens.
const DIRECTORY: OFlag = OFlag::O_RDONLY
    .union(OFlag::O_DIRECTORY)
    .union(OFlag::O_NOFOLLOW);

/// How a walk makes a directory that is missing: of the mode `mode`, and as the user `root`, the
/// uid that `main.rs` passed down as root's (SEC-root-gives-what-it-made §2, §3).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Making {
    pub(crate) root: u32,
    pub(crate) mode: u32,
}

/// Opens the directories `names` from `/`, each by itself and none through a link, and returns
/// the last. With `making`, it makes each one missing ([`make_at`]); without, it returns `None` at
/// the first one missing and changes nothing. It shows `visit` each directory it opened, `/`
/// first, with its path.
pub(crate) fn walk_visiting(
    names: &[OsString],
    making: Option<Making>,
    visit: &mut dyn FnMut(&Path, &OwnedFd) -> Result<(), String>,
) -> Result<Option<OwnedFd>, String> {
    let mut dir = OwnedFd::from(File::open("/").map_err(|e| format!("cannot open /: {e}"))?);
    let mut walked = PathBuf::from("/");
    visit(&walked, &dir)?;
    for name in names {
        walked.push(name);
        let at = |e: String| format!("{} {e}", walked.display());
        let opened = openat(
            &dir,
            name.as_os_str(),
            DIRECTORY | OFlag::O_CLOEXEC,
            Mode::empty(),
        );
        dir = match (opened, making) {
            (Ok(next), _) => next,
            (Err(Errno::ENOENT), Some(making)) => match make_at(&dir, name, making).map_err(at)? {
                Some((next, _)) => next,
                // Made by another process meanwhile: one that existed, which keeps its mode.
                None => open(&dir, name, DIRECTORY).map_err(at)?,
            },
            (Err(Errno::ENOENT), None) => return Ok(None),
            (Err(e), _) => return Err(at(why(e))),
        };
        visit(&walked, &dir)?;
    }
    Ok(Some(dir))
}

/// Makes the directory `name` of `parent` of the mode `making` names, and opens it; `None` where
/// `name` exists. It returns whether this run made it: where the `mkdirat` succeeded and the
/// descriptor it then opened shows a directory of `making.root` that holds no entry. Only such a
/// directory gets the mode, whatever the umask. The name is opened again after the `mkdirat`, so
/// another process may have put a directory of its own or of root's there; one that holds an
/// entry keeps its mode, and one of root's that holds none holds nothing of root's
/// (SEC-root-gives-what-it-made §3).
fn make_at(
    parent: &OwnedFd,
    name: &OsStr,
    making: Making,
) -> Result<Option<(OwnedFd, bool)>, String> {
    let mode = Mode::from_bits_truncate(making.mode);
    match mkdirat(parent, name, mode) {
        Ok(()) => {}
        Err(Errno::EEXIST) => return Ok(None),
        Err(e) => return Err(format!("cannot be made: {e}")),
    }
    let dir = open(parent, name, DIRECTORY)?;
    let made = owned_and_empty(&dir, making.root).map_err(|e| format!("cannot be read: {e}"))?;
    if made {
        fchmod(&dir, mode).map_err(|e| format!("cannot be given its mode: {e}"))?;
    }
    Ok(Some((dir, made)))
}

/// Whether the directory `dir` is of the user `uid` and holds no entry besides `.` and `..`.
pub(crate) fn owned_and_empty(dir: &OwnedFd, uid: u32) -> Result<bool, Errno> {
    if fstat(dir)?.st_uid != uid {
        return Ok(false);
    }
    let mut listing = Dir::openat(
        dir,
        ".",
        OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC,
        Mode::empty(),
    )?;
    for entry in listing.iter() {
        let name = entry?.file_name().to_bytes().to_owned();
        if name != b"." && name != b".." {
            return Ok(false);
        }
    }
    Ok(true)
}

/// [`walk_visiting`] without a visit, and without making a directory.
pub(crate) fn walk(names: &[OsString]) -> Result<Option<OwnedFd>, String> {
    walk_visiting(names, None, &mut |_, _| Ok(()))
}

/// [`walk`] for a read by the walk `reading` of a command: where the command runs as root, it
/// refuses a directory on the way that every user may write to without the sticky bit, or that a
/// user owns whom the walk does not trust there ([`Walker::may_pass`]). For a walk of
/// [`Walker::reading_from`], the owner of the home is trusted from the directory the walk opened
/// as the home down (SEC-root-refuses-third-user-directories §4).
fn walk_reading(names: &[OsString], reading: Walker) -> Result<Option<OwnedFd>, String> {
    let mut below_home = false;
    walk_visiting(names, None, &mut |path, dir| {
        if !reading.holds() {
            return Ok(());
        }
        let stat = fstat(dir).map_err(|e| format!("{} cannot be read: {e}", path.display()))?;
        below_home = below_home || reading.home.is_some_and(|home| home.is(&stat));
        reading.may_pass(&stat, path, below_home)
    })
}

/// Opens the directory of `path` from `/`, each directory on the way by itself and none through
/// a link, and returns it with the last name of `path`; `None` where a directory on the way is
/// missing. With `reading`, as [`walk_reading`].
fn find_parent(path: &Path, reading: Walker) -> Result<Option<(OwnedFd, OsString)>, String> {
    let mut names = names(path)?;
    let name = names.pop().unwrap_or_default();
    Ok(walk_reading(&names, reading)?.map(|dir| (dir, name)))
}

/// Opens `name` in `dir` with `flags`, and says why not as the end of a sentence that names it.
pub(crate) fn open(dir: &OwnedFd, name: &OsStr, flags: OFlag) -> Result<OwnedFd, String> {
    openat(dir, name, flags | OFlag::O_CLOEXEC, Mode::empty()).map_err(why)
}

/// Why `openat` failed, as the end of a sentence that names the path.
pub(crate) fn why(e: Errno) -> String {
    match e {
        Errno::ELOOP | Errno::ENOTDIR => "is a symbolic link or no directory; the command \
                                          follows no link on the way to what it reads, writes, \
                                          or gives to the service user"
            .to_owned(),
        e => format!("cannot be opened: {e}"),
    }
}

/// The kind of the entry `name` of `dir`, a link not followed.
pub(crate) fn kind_at(dir: &OwnedFd, name: &OsStr) -> Result<SFlag, Errno> {
    fstatat(dir, name, AtFlags::AT_SYMLINK_NOFOLLOW)
        .map(|stat| SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT)
}

/// Opens the regular file `path` for reading, from `/` and none of it through a link; `None`
/// where it or a directory on the way does not exist. It refuses a link or a `..` on the way or
/// in place of the file, an entry that is no regular file, and a file with a second hard link,
/// which may name a file of root's elsewhere. Where the walk `reading` is a command's run as root,
/// the import's or the migration's, it refuses a directory on the way, the file's own included,
/// that every user may write to without the sticky bit
/// (SEC-root-refuses-world-writable-directories §2).
pub(crate) fn read_file(path: &Path, reading: Walker) -> io::Result<Option<File>> {
    let refused = |why: String| io::Error::new(io::ErrorKind::PermissionDenied, why);
    let Some((dir, name)) = find_parent(path, reading).map_err(refused)? else {
        return Ok(None);
    };
    let refuse = |why: &str| refused(format!("{} {why}", path.display()));
    // A first look without opening it: a link, a device, or a pipe is never opened.
    match kind_at(&dir, &name) {
        Ok(kind) if kind == SFlag::S_IFREG => {}
        Ok(_) => {
            return Err(refuse(
                "is a symbolic link or no regular file; the import and the migration follow no \
                 link and read nothing but files",
            ));
        }
        Err(Errno::ENOENT) => return Ok(None),
        Err(e) => return Err(refuse(&format!("cannot be read: {e}"))),
    }
    let flags = OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_NOCTTY;
    let file = File::from(open(&dir, &name, flags).map_err(|e| refuse(&e))?);
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(refuse("was replaced while the migration opened it"));
    }
    if meta.nlink() != 1 {
        return Err(refuse(
            "has a second hard link, which may name a file of root's elsewhere; the import and \
             the migration read no such file",
        ));
    }
    Ok(Some(file))
}

/// Opens the regular file `name` of the directory `dir`, which is `path`, for reading; `None`
/// where it does not exist. It refuses a link in place of the file, an entry that is no regular
/// file, and a file with a second hard link, which may name a file of root's elsewhere.
pub(crate) fn open_file_at(
    dir: &OwnedFd,
    name: &OsStr,
    path: &Path,
) -> Result<Option<File>, String> {
    let refuse = |why: &str| format!("{} {why}", path.display());
    // A first look without opening it: a link, a device, or a pipe is never opened.
    match kind_at(dir, name) {
        Ok(kind) if kind == SFlag::S_IFREG => {}
        Ok(_) => {
            return Err(refuse(
                "is a symbolic link or no regular file; the command follows no link",
            ));
        }
        Err(Errno::ENOENT) => return Ok(None),
        Err(e) => return Err(refuse(&format!("cannot be read: {e}"))),
    }
    let flags = OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_NOCTTY;
    let file = File::from(open(dir, name, flags).map_err(|e| refuse(&e))?);
    let meta = file
        .metadata()
        .map_err(|e| refuse(&format!("cannot be read: {e}")))?;
    if !meta.is_file() {
        return Err(refuse("was replaced while the command opened it"));
    }
    if meta.nlink() != 1 {
        return Err(refuse(
            "has a second hard link, which may name a file of root's elsewhere",
        ));
    }
    Ok(Some(file))
}

/// Replaces the entry `name` of the directory `dir`, which is `path`, by a new file of `content`
/// and mode `mode`, of the user and group `owner` where one is named: a new file beside it,
/// `<name>.new`, made with no link followed and synced, renamed into place, and the directory
/// synced. A link in place of the file is replaced, never followed.
pub(crate) fn replace_at(
    dir: &OwnedFd,
    name: &OsStr,
    path: &Path,
    content: &[u8],
    mode: u32,
    owner: Option<(u32, u32)>,
) -> Result<(), String> {
    let failed = |e: &dyn std::fmt::Display| format!("cannot write {}: {e}", path.display());
    let mut staged = name.to_owned();
    staged.push(".new");
    let staged = staged.as_os_str();
    match unlinkat(dir, staged, UnlinkatFlags::NoRemoveDir) {
        Ok(()) | Err(Errno::ENOENT) => {}
        Err(e) => return Err(failed(&e)),
    }
    let written = write_new_at(dir, staged, path, content, mode, owner)
        .and_then(|()| renameat(dir, staged, dir, name).map_err(|e| failed(&e)))
        .and_then(|()| fsync(dir).map_err(|e| failed(&e)));
    if written.is_err() {
        let _ = unlinkat(dir, staged, UnlinkatFlags::NoRemoveDir);
    }
    written
}

/// Writes the new entry `name` of the directory `dir`, which is `path`, as a file of `content`
/// and mode `mode`, of the user and group `owner` where one is named, given before a byte of it
/// is written, and synced. It refuses an entry that exists, a link among them, and follows none;
/// where it fails after it made the file, it removes it.
pub(crate) fn write_new_at(
    dir: &OwnedFd,
    name: &OsStr,
    path: &Path,
    content: &[u8],
    mode: u32,
    owner: Option<(u32, u32)>,
) -> Result<(), String> {
    let failed = |e: &dyn std::fmt::Display| format!("cannot write {}: {e}", path.display());
    let flags = OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_NOFOLLOW;
    let mut file = File::from(
        openat(
            dir,
            name,
            flags | OFlag::O_CLOEXEC,
            Mode::from_bits_truncate(mode),
        )
        .map_err(|e| failed(&e))?,
    );
    let written = owner
        .map_or(Ok(()), |(uid, gid)| {
            std::os::unix::fs::fchown(&file, Some(uid), Some(gid))
                .map_err(|e| format!("cannot give {} to the service user: {e}", path.display()))
        })
        .and_then(|()| {
            file.write_all(content)
                .and_then(|()| file.sync_all())
                .map_err(|e| failed(&e))
        });
    if written.is_err() {
        let _ = unlinkat(dir, name, UnlinkatFlags::NoRemoveDir);
    }
    written
}

/// Renames the entry `from` of the directory `dir` to `to` there, which replaces a link at `to`
/// and follows none, and syncs the directory.
pub(crate) fn rename_at(dir: &OwnedFd, from: &OsStr, to: &OsStr) -> Result<(), Errno> {
    renameat(dir, from, dir, to).and_then(|()| fsync(dir))
}

/// The names of the entries of the directory `path`, each with its kind, a link not followed,
/// the directory opened from `/` and none of it through a link; `None` where it or a directory
/// on the way does not exist. It refuses a directory as [`read_file`] does, the directory itself
/// included.
pub(crate) fn list(path: &Path, reading: Walker) -> io::Result<Option<Vec<(OsString, SFlag)>>> {
    let refused = |why: String| io::Error::new(io::ErrorKind::PermissionDenied, why);
    let Some(dir) = walk_reading(&names(path).map_err(refused)?, reading).map_err(refused)? else {
        return Ok(None);
    };
    let listing = dir.try_clone()?;
    let mut listing = Dir::from_fd(listing)?;
    let mut listed = Vec::new();
    for entry in listing.iter() {
        let entry = entry?;
        let name = OsStr::from_bytes(entry.file_name().to_bytes());
        if name == "." || name == ".." {
            continue;
        }
        let kind = match kind_at(&dir, name) {
            Ok(kind) => kind,
            // Removed since the listing.
            Err(Errno::ENOENT) => continue,
            Err(e) => return Err(e.into()),
        };
        listed.push((name.to_owned(), kind));
    }
    Ok(Some(listed))
}

/// How a command walks for the service user (SEC-root-gives-what-it-made): `root`, the uid that
/// `main.rs` passed down as root's, the command's own effective uid; `service`, the service user
/// whose access the walk checks; whether the walk gives that user what it made, which it does
/// only where the command runs as root (`crate::service_user::given_as`); and `home`, the home
/// that a walk of `import-php` run as root reads, which gives nothing ([`Walker::reading_from`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Walker {
    pub(crate) root: u32,
    pub(crate) service: Option<ServiceUser>,
    pub(crate) gives: bool,
    pub(crate) home: Option<Home>,
}

/// The home of a PHP node that `import-php` run as root reads, as the descriptor the walk opened
/// showed it: its owner, whom the walk trusts from the home down, and the device and inode that
/// mark it (SEC-root-refuses-third-user-directories §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Home {
    uid: u32,
    dev: nix::libc::dev_t,
    ino: nix::libc::ino_t,
}

impl Home {
    /// Whether `stat` is of the home.
    fn is(self, stat: &FileStat) -> bool {
        stat.st_dev == self.dev && stat.st_ino == self.ino
    }
}

impl Walker {
    /// The walk of a command that gives what it made to `given`, the service user where the
    /// command runs as root, and checks that user's access; it checks and gives nothing where
    /// `given` is none.
    pub(crate) fn giving(root: u32, given: Option<ServiceUser>) -> Self {
        Walker {
            root,
            service: given,
            gives: true,
            home: None,
        }
    }

    /// The walk of the reads of `import-php` run as root, which gives nothing and checks no
    /// service user's access: it trusts root, and the owner of `home` from the home down
    /// (SEC-root-refuses-third-user-directories §4).
    pub(crate) fn reading_from(root: u32, home: Home) -> Self {
        Walker {
            root,
            service: None,
            gives: false,
            home: Some(home),
        }
    }

    /// The walk of a command whose effective uid is `root`, which reads and writes the files the
    /// operator names by path where it runs as root as `as_root` trusts ([`AsRoot`]), and checks
    /// and gives nothing otherwise (SEC-root-walks-named-paths §2).
    pub(crate) fn of(root: u32, as_root: Option<AsRoot>) -> Self {
        match as_root {
            Some(AsRoot::Service(service)) => Walker::giving(root, Some(service)),
            Some(AsRoot::Home(home)) => Walker::reading_from(root, home),
            None => Walker::giving(root, None),
        }
    }

    /// Whether the walk is of a command run as root, which refuses a directory another user
    /// could replace entries in: one that gives, or one that reads from a home.
    fn holds(self) -> bool {
        self.given().is_some() || self.home.is_some()
    }

    /// The service user the walk gives what it made to.
    fn given(self) -> Option<ServiceUser> {
        self.service.filter(|_| self.gives)
    }

    /// How a directory the walk makes is made: of the mode `mode`, by [`Walker::root`].
    fn making(self, mode: u32) -> Making {
        Making {
            root: self.root,
            mode,
        }
    }

    /// Whether the directory `dir`, which is `path`, is root's and holds no entry, so that the
    /// walk gives it ([`Walker::give_directory`]).
    fn roots_and_empty(self, dir: &OwnedFd, path: &Path) -> Result<bool, String> {
        owned_and_empty(dir, self.root)
            .map_err(|e| format!("{} cannot be read: {e}", path.display()))
    }

    /// Gives the directory `dir`, which is `path`, to the service user where the walk gives and
    /// the descriptor shows it root's and empty, whether the walk made it or found it; its mode
    /// stays as it is (SEC-root-gives-what-it-made §4).
    fn give_directory(self, dir: &OwnedFd, path: &Path) -> Result<(), String> {
        let Some(given) = self.given() else {
            return Ok(());
        };
        if self.roots_and_empty(dir, path)? {
            std::os::unix::fs::fchown(dir, Some(given.uid), Some(given.gid))
                .map_err(|e| format!("cannot give {} to the service user: {e}", path.display()))?;
        }
        Ok(())
    }

    /// Refuses the directory `dir`, which is `path`, where the command runs as root and the
    /// descriptor shows that another user could rename or replace there what the command reads,
    /// writes, or gives below it ([`Walker::may_pass`]). A walk of [`Walker::reading_from`]
    /// trusts no owner of a home here.
    pub(crate) fn may_write_below(self, dir: &OwnedFd, path: &Path) -> Result<(), String> {
        if !self.holds() {
            return Ok(());
        }
        let stat = fstat(dir).map_err(|e| format!("{} cannot be read: {e}", path.display()))?;
        self.may_pass(&stat, path, false)
    }

    /// Refuses the directory `path` of `stat`, of a walk that [`Walker::holds`], where:
    ///
    /// - its mode lets every user write to it without the sticky bit. The sticky bit, as `/tmp`
    ///   has it, and a group's write pass (SEC-root-refuses-world-writable-directories);
    /// - a user owns it that is neither root, [`Walker::root`] or the owner of `/`, nor the user
    ///   the walk trusts there: the service user it gives to, or the owner of its home where
    ///   `below_home`, the directory being the home or one the walk opened below it
    ///   (SEC-root-refuses-third-user-directories).
    fn may_pass(self, stat: &FileStat, path: &Path, below_home: bool) -> Result<(), String> {
        shut_to_every_user(stat, path)?;
        let owner = stat.st_uid;
        let trusted = match (self.given(), self.home) {
            (Some(given), _) => Some((given.uid, "the service user")),
            (None, Some(home)) => below_home.then_some((home.uid, "the owner of --home")),
            (None, None) => return Ok(()),
        };
        if owner == self.root
            || trusted.is_some_and(|(uid, _)| uid == owner)
            || owner == owner_of_root()?
        {
            return Ok(());
        }
        let path = path.display();
        Err(match trusted {
            Some((uid, who)) => format!(
                "{path} is owned by the user {owner}, neither by root, which runs the command, \
                 nor by {who} ({uid}), so that user could replace what a command run as root \
                 reads or writes below it: name a path whose directories root or {who} owns, or, \
                 where this directory serves the command alone, give it to {who}, as \
                 `chown {uid} {path}`"
            ),
            None => format!(
                "{path} is owned by the user {owner}, not by root, which runs the command, and \
                 lies outside --home, where the import run as root trusts root alone, so that \
                 user could replace what the import reads below it: name a --home whose \
                 directories above it root owns, and keep what the import reads outside --home \
                 in directories of root's"
            ),
        })
    }

    /// Refuses the missing directory `path`, which the second pass would make, where the walk
    /// gives nothing and the service user is not the command's own user: the second pass would
    /// leave it the command's own, of [`DIRECTORY_MODE`], which only the uid of
    /// [`Walker::root`] writes to (D20). The first pass refuses it so before anything is made.
    fn may_make(self, path: &Path) -> Result<(), String> {
        match self.service {
            Some(service) if !self.gives && service.uid != self.root => Err(format!(
                "{path} is missing, and a command run as another user than root would make it \
                 its own, which the service user ({uid}:{gid}) cannot write to: make it that \
                 user's first, running `install -d -o {uid} -g {gid} {path}` as root, or run \
                 the command as root",
                path = path.display(),
                uid = service.uid,
                gid = service.gid,
            )),
            _ => Ok(()),
        }
    }

    /// Refuses the directory `dir`, which is `path`, where the service user cannot write to it,
    /// telling the operator `then`; where the walk would give it, as root's and empty, the bits of
    /// its owner decide, which the service user then is. Nothing changes.
    fn may_write(self, dir: &OwnedFd, path: &Path, then: &str) -> Result<(), String> {
        let Some(service) = self.service else {
            return Ok(());
        };
        if self.gives && self.roots_and_empty(dir, path)? {
            service.may_once_given(path, dir, Access::Write, then)
        } else {
            service.may(path, dir, Access::Write, then)
        }
    }
}

/// Refuses the directory `path` of `stat` where its mode lets every user write to it without
/// the sticky bit (SEC-root-refuses-world-writable-directories).
fn shut_to_every_user(stat: &FileStat, path: &Path) -> Result<(), String> {
    let mode = stat.st_mode & 0o7777;
    if mode & 0o002 == 0 || mode & 0o1000 != 0 {
        return Ok(());
    }
    Err(format!(
        "{path} has the mode {mode:o}, which lets every user write to it without the sticky bit, \
         so any local user could replace what a command run as root writes below it: run \
         `chmod o-w {path}`, or `chmod +t {path}` where every user must write to it",
        path = path.display()
    ))
}

/// The owner of `/`, root on a host, whose directories, such as `/tmp`, a walk passes. It is
/// read from `/`, which only root may replace, so that no uid is compared with 0 here
/// (SEC-root-refuses-third-user-directories §1, §3).
fn owner_of_root() -> Result<u32, String> {
    stat("/")
        .map(|stat| stat.st_uid)
        .map_err(|e| format!("cannot read /: {e}"))
}

/// The home `path` of a PHP node as [`Walker::reading_from`] takes it: opened from `/`, none of it
/// through a link, its owner and its inode read from the descriptor. It checks no mode and no
/// owner on the way: each read of the import walks from `/` again and checks every directory
/// (SEC-root-refuses-third-user-directories §4).
///
/// # Errors
/// Where `path` or a directory on the way is missing or cannot be opened, naming it.
pub(crate) fn home_of(path: &Path) -> Result<Home, String> {
    let dir = walk(&names(path)?)?.ok_or_else(|| format!("{} does not exist", path.display()))?;
    let stat = fstat(&dir).map_err(|e| format!("{} cannot be read: {e}", path.display()))?;
    Ok(Home {
        uid: stat.st_uid,
        dev: stat.st_dev,
        ino: stat.st_ino,
    })
}

/// Opens the directory of the file `path` that the operator named, from `/`, each directory by
/// itself and none through a link, and returns it with the file's name. Where the walk `named`
/// is a command's run as root, it refuses a directory on the way, the file's own included, as
/// [`walk_reading`] does (SEC-root-walks-named-paths §2).
fn named_parent(path: &Path, named: Walker) -> Result<(OwnedFd, OsString), String> {
    find_parent(path, named)?.ok_or_else(|| {
        format!(
            "cannot write {}: its directory does not exist",
            path.display()
        )
    })
}

/// The text of the file `path` that the operator named, read through the directory the walk
/// `named` opened, of `at_most` bytes at most. It refuses a link on the way or in the file's
/// place, an entry that is no regular file, a file with a second hard link, and, where the
/// command runs as root, a directory as [`walk_reading`] does (SEC-root-walks-named-paths §2).
pub(crate) fn read_named(path: &Path, named: Walker, at_most: u64) -> Result<String, String> {
    let missing = || format!("cannot read {}: No such file or directory", path.display());
    let (dir, name) = find_parent(path, named)?.ok_or_else(missing)?;
    if kind_at(&dir, &name) == Ok(SFlag::S_IFLNK) {
        return Err(format!(
            "{} is a symbolic link; the command follows no link in place of the file it reads: \
             name the file it leads to",
            path.display()
        ));
    }
    let file = open_file_at(&dir, &name, path)?.ok_or_else(missing)?;
    let mut text = String::new();
    #[allow(clippy::disallowed_methods, reason = "bounded to at_most + 1 by take")]
    std::io::Read::read_to_string(&mut std::io::Read::take(&file, at_most + 1), &mut text)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if text.len() as u64 > at_most {
        return Err(format!(
            "{} holds more than {at_most} bytes",
            path.display()
        ));
    }
    Ok(text)
}

/// Refuses the file `path` that the operator named for a new file where it exists, a link
/// among them, or where its directory is refused as [`named_parent`] refuses it. It writes
/// nothing: the migration checks `--output` so before it writes anything
/// (SEC-root-walks-named-paths §4).
pub(crate) fn check_new_named(path: &Path, named: Walker) -> Result<(), String> {
    let (dir, name) = named_parent(path, named)?;
    match kind_at(&dir, &name) {
        Err(Errno::ENOENT) => Ok(()),
        Ok(_) => Err(format!("{} exists; it is never replaced", path.display())),
        Err(e) => Err(format!("cannot write {}: {e}", path.display())),
    }
}

/// Writes the new file `path` that the operator named, of `content` and mode `mode`, of the
/// command's own user and the group `gid`, through the directory [`named_parent`] opened. It
/// refuses an entry that exists, a link among them, and follows none; where it fails after it
/// made the file, it removes it. It gives nothing to the service user: the file stays the
/// command's own (SEC-root-walks-named-paths §3).
pub(crate) fn write_new_named(
    path: &Path,
    content: &[u8],
    mode: u32,
    gid: u32,
    named: Walker,
) -> Result<(), String> {
    let (dir, name) = named_parent(path, named)?;
    let failed = |e: &dyn std::fmt::Display| format!("cannot write {}: {e}", path.display());
    // O_EXCL fails on any entry there, a link among them, without following it.
    let flags = OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL;
    let mut file = match openat(
        &dir,
        name.as_os_str(),
        flags | OFlag::O_CLOEXEC,
        Mode::from_bits_truncate(mode),
    ) {
        Ok(file) => File::from(file),
        Err(Errno::EEXIST) => {
            return Err(format!(
                "{} exists, or a link stands in its place: the command writes no file that \
                 exists and follows no link",
                path.display()
            ));
        }
        Err(e) => return Err(failed(&e)),
    };
    let written = std::os::unix::fs::fchown(&file, None, Some(gid))
        .map_err(|e| format!("cannot give {} to the group {gid}: {e}", path.display()))
        .and_then(|()| {
            file.write_all(content)
                .and_then(|()| file.sync_all())
                .map_err(|e| failed(&e))
        });
    if written.is_err() {
        let _ = unlinkat(&dir, name.as_os_str(), UnlinkatFlags::NoRemoveDir);
    }
    written
}

/// Replaces the file `path` that the operator named by `content`, through the directory
/// [`named_parent`] opened: a new file beside it, of a name this run alone uses, with the old
/// file's owner, group, and permission bits, synced, renamed over it, and the directory synced.
/// An error of that last sync is reported although the file was replaced. It refuses
/// a link in place of the file, and an entry that is no regular file. SELinux labels and ACLs of
/// the old file are not carried over (SEC-root-walks-named-paths §5).
pub(crate) fn replace_named(path: &Path, content: &[u8], named: Walker) -> Result<(), String> {
    let (dir, name) = named_parent(path, named)?;
    let failed = |e: &dyn std::fmt::Display| format!("cannot write {}: {e}", path.display());
    let old =
        fstatat(&dir, name.as_os_str(), AtFlags::AT_SYMLINK_NOFOLLOW).map_err(|e| failed(&e))?;
    match SFlag::from_bits_truncate(old.st_mode) & SFlag::S_IFMT {
        SFlag::S_IFREG => {}
        SFlag::S_IFLNK => {
            return Err(format!(
                "{} is a symbolic link; the command follows no link in place of the file it \
                 replaces: name the file it leads to",
                path.display()
            ));
        }
        _ => return Err(failed(&"it is no regular file")),
    }
    // A name of this run alone, so that two commands at once never take each other's file.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.subsec_nanos());
    let mut staged = OsString::from(".");
    staged.push(&name);
    staged.push(format!(".{}.{nanos:09}.new", std::process::id()));
    let flags = OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_NOFOLLOW;
    let mut file = File::from(
        openat(
            &dir,
            staged.as_os_str(),
            flags | OFlag::O_CLOEXEC,
            Mode::from_bits_truncate(0o600),
        )
        .map_err(|e| failed(&e))?,
    );
    let written = std::os::unix::fs::fchown(&file, Some(old.st_uid), Some(old.st_gid))
        .and_then(|()| {
            // The permission bits alone: a configuration carries no setuid, setgid, or sticky bit.
            fchmod(&file, Mode::from_bits_truncate(old.st_mode & 0o777)).map_err(io::Error::from)
        })
        .and_then(|()| file.write_all(content))
        .and_then(|()| file.sync_all())
        .map_err(|e| failed(&e))
        .and_then(|()| rename_at(&dir, &staged, &name).map_err(|e| failed(&e)));
    if written.is_err() {
        let _ = unlinkat(&dir, staged.as_os_str(), UnlinkatFlags::NoRemoveDir);
    }
    written
}

/// What the service user does with the files in a directory the walk gives files in, which the
/// refusal of that directory names.
#[derive(Clone, Copy)]
pub(crate) enum Kept {
    /// It renews the node's key and certificate of the hub link there: the enrollment, and
    /// `csr` and `certificate` with `--hub-link`.
    Renewed,
    /// It owns the CA certificate of the hub link there, as the enrollment leaves it: `trust
    /// --hub-link`.
    HubCa,
    /// It owns the files the migration wrote there: the node's key, certificate, and CA
    /// certificate, and the state store.
    #[cfg_attr(not(feature = "php-hub"), allow(dead_code))]
    Migrated,
}

impl Kept {
    /// What the operator does where the service user `owner` cannot write to the directory
    /// `dir`.
    fn hint(self, owner: ServiceUser, dir: &Path) -> String {
        let (why, elsewhere) = match self {
            Kept::Renewed => (
                "the node renews its certificate of the hub link there as that user",
                " in [hub-link] or with --pki",
            ),
            Kept::HubCa => (
                "the CA certificate of the hub link is kept there as that user's, as `imedge \
                 enroll` keeps it",
                " as [hub-link] ca",
            ),
            Kept::Migrated => (
                "the node keeps the files the migration writes there as that user's",
                "",
            ),
        };
        let or = if elsewhere.is_empty() {
            String::new()
        } else {
            format!(", or name another{elsewhere}")
        };
        format!(
            "{why}: give it the directory, as `chown {}:{} {}`{or}",
            owner.uid,
            owner.gid,
            dir.display()
        )
    }

    /// What the operator does where the service user cannot enter a directory on the way.
    fn enter_hint(self) -> &'static str {
        match self {
            Kept::Renewed | Kept::HubCa => {
                "the node reads the files of the hub link below it as that user: open the way to \
                 it, or name another directory in [hub-link] or with --pki"
            }
            Kept::Migrated => {
                "the node reads the files the migration writes below it as that user: open the \
                 way to it"
            }
        }
    }
}

/// The directory of `file`, the working directory for a bare name.
fn directory_of(file: &Path) -> Result<PathBuf, String> {
    match file.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => Ok(dir.to_owned()),
        Some(_) => std::env::current_dir()
            .map_err(|e| format!("cannot find the directory of {}: {e}", file.display())),
        None => Err(format!("{} names no file", file.display())),
    }
}

/// Opens the directory `dir` from `/`, none through a link, making each one missing with
/// `making`; with the service user of `walker`, it refuses a directory on the way and `dir`
/// itself where that user cannot enter it, since the node reads the files below it as that user,
/// and, where the walk gives, where every user may write to it ([`Walker::may_write_below`]).
fn walk_checked(
    dir: &Path,
    making: Option<Making>,
    walker: Walker,
    kept: Kept,
) -> Result<Option<OwnedFd>, String> {
    let mut enter = |path: &Path, opened: &OwnedFd| {
        walker.may_write_below(opened, path)?;
        match walker.service {
            Some(service) => service.may(path, opened, Access::Enter, kept.enter_hint()),
            None => Ok(()),
        }
    };
    walk_visiting(&names(dir)?, making, &mut enter)
}

/// The first pass of a command, which checks alone and changes nothing: the service user of
/// `walker` must enter each directory on the way to each of `files`, and write to the directory
/// of each where it exists, as it will once the second pass ([`open_given`]) gave it. The command
/// runs it before it writes anything (SEC-root-gives-what-it-made §5).
///
/// # Errors
/// Naming the first directory the service user could not enter or write to, or every user may
/// write to without the sticky bit where the walk gives, or a link or a `..` on the way.
pub(crate) fn check(files: &[&Path], walker: Walker, kept: Kept) -> Result<(), String> {
    let Some(service) = walker.service else {
        return Ok(());
    };
    for file in files {
        let path = directory_of(file)?;
        match walk_checked(&path, None, walker, kept)? {
            Some(dir) => walker.may_write(&dir, &path, &kept.hint(service, &path))?,
            None => walker.may_make(&path)?,
        }
    }
    Ok(())
}

/// The second pass, for the file `file`: it opens the directory of `file` from `/`, none through
/// a link, and makes each one missing, of [`DIRECTORY_MODE`]. It gives that directory to the
/// service user where the descriptor it opened shows it root's and empty, and only that one: a
/// directory further out that it made stays root's. It then refuses the directory, on that
/// descriptor, where the service user cannot write to it, whatever the first pass found
/// (SEC-root-gives-what-it-made §4, §6).
///
/// # Errors
/// Where the service user cannot enter a directory on the way or write to the directory of
/// `file`, or where the walk gives and every user may write to one of them without the sticky
/// bit, naming it, or where a link or a `..` lies on the way.
pub(crate) fn open_given(file: &Path, walker: Walker, kept: Kept) -> Result<At, String> {
    let path = directory_of(file)?;
    let making = walker.making(DIRECTORY_MODE);
    let dir = walk_checked(&path, Some(making), walker, kept)?
        .ok_or_else(|| format!("cannot open {}", path.display()))?;
    walker.give_directory(&dir, &path)?;
    if let Some(service) = walker.service {
        service.may(&path, &dir, Access::Write, &kept.hint(service, &path))?;
    }
    let name = file
        .file_name()
        .ok_or_else(|| format!("{} names no file", file.display()))?
        .to_owned();
    Ok(At {
        dir,
        name,
        path: file.to_owned(),
        walker,
    })
}

/// Opens the directory `path`, the entry of `parent` by its last name, without following a link,
/// and refuses it where the service user of `walker` cannot write to it, telling the operator
/// `then`. With `make`, it makes it where it is missing, of [`DIRECTORY_MODE`], and gives it to
/// the service user where it is root's and empty; without, it changes nothing, and returns `None`
/// where it is missing, but refuses a missing one that the call with `make` would leave the
/// command's own where the service user cannot write to it ([`Walker::may_make`]). Where the walk
/// gives, it refuses a directory every user may write to ([`Walker::may_write_below`]).
#[cfg_attr(not(feature = "php-hub"), allow(dead_code))]
pub(crate) fn open_directory_at(
    parent: &OwnedFd,
    path: &Path,
    walker: Walker,
    make: bool,
    then: &str,
) -> Result<Option<OwnedFd>, String> {
    let name = path.file_name().unwrap_or_default();
    let at = |e: String| format!("{} {e}", path.display());
    let dir = match openat(parent, name, DIRECTORY | OFlag::O_CLOEXEC, Mode::empty()) {
        Ok(dir) => dir,
        Err(Errno::ENOENT) if make => {
            match make_at(parent, name, walker.making(DIRECTORY_MODE)).map_err(at)? {
                Some((dir, _)) => dir,
                None => open(parent, name, DIRECTORY).map_err(at)?,
            }
        }
        Err(Errno::ENOENT) => return walker.may_make(path).map(|()| None),
        Err(e) => return Err(at(why(e))),
    };
    walker.may_write_below(&dir, path)?;
    if make {
        walker.give_directory(&dir, path)?;
        if let Some(service) = walker.service {
            service.may(path, &dir, Access::Write, then)?;
        }
    } else {
        walker.may_write(&dir, path, then)?;
    }
    Ok(Some(dir))
}

/// Makes a new private directory below `base` under the first name of `names` that nothing holds
/// yet, of mode `mode`, and the empty file `file` in it, of mode 0600, opened for writing. A name
/// that exists, a link among them, is never used. It gives both to the service user before a byte
/// is written, where the walk gives (SEC-root-gives-what-it-made §7).
///
/// # Errors
/// Where `base` is missing or lies behind a link, every user may write to it or to a directory
/// on the way where the walk gives, no name of `names` is free, or the directory made was
/// replaced before it was opened.
#[cfg_attr(not(feature = "php-hub"), allow(dead_code))]
pub(crate) fn make_private(
    base: &Path,
    names: &mut dyn Iterator<Item = io::Result<String>>,
    file: &OsStr,
    mode: u32,
    walker: Walker,
) -> Result<(PathBuf, File), String> {
    let mut below = |path: &Path, dir: &OwnedFd| walker.may_write_below(dir, path);
    let parent = walk_visiting(&self::names(base)?, None, &mut below)?
        .ok_or_else(|| format!("{} does not exist", base.display()))?;
    for _ in 0..16 {
        let Some(name) = names.next() else { break };
        let name = name.map_err(|e| format!("no name below {}: {e}", base.display()))?;
        let path = base.join(&name);
        let at = |e: String| format!("{} {e}", path.display());
        let Some((dir, made)) =
            make_at(&parent, OsStr::new(&name), walker.making(mode)).map_err(at)?
        else {
            continue;
        };
        if !made {
            return Err(at("was replaced as soon as it was made".into()));
        }
        walker.give_directory(&dir, &path)?;
        let file = At {
            dir,
            name: file.to_owned(),
            path: path.join(file),
            walker,
        }
        .create_new(OFlag::O_WRONLY, 0o600)?;
        return Ok((path, file));
    }
    Err(format!(
        "no new directory could be made below {}",
        base.display()
    ))
}

/// Gives the entry `name` of the directory `dir`, which is `path`, to the service user where the
/// walk gives: the inventory of a metric store, which the RRD adapter wrote through the store's
/// descriptor (SEC-root-gives-what-it-made §7). The inventory is a file, so it refuses a link in
/// place of the entry, an entry that is no regular file, a directory too, a file with a second
/// hard link, and an entry of a user that is neither root nor the service user.
///
/// # Errors
/// Naming `path` and why it was refused, or why it could not be given.
#[cfg_attr(not(feature = "php-hub"), allow(dead_code))]
pub(crate) fn give_entry(
    dir: &OwnedFd,
    name: &OsStr,
    path: &Path,
    walker: Walker,
) -> Result<(), String> {
    let Some(given) = walker.given() else {
        return Ok(());
    };
    let refuse = |why: &str| format!("{} {why}", path.display());
    // A first look without opening it: a link, a device, or a pipe is never opened.
    let kind = kind_at(dir, name).map_err(|e| refuse(&format!("cannot be read: {e}")))?;
    if kind != SFlag::S_IFREG {
        return Err(refuse(
            "is a symbolic link or no regular file; a command run as root follows no link and \
             gives the service user no entry but the file it wrote here",
        ));
    }
    let flags = OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_NOCTTY;
    let file = File::from(open(dir, name, flags).map_err(|e| refuse(&e))?);
    let meta = file
        .metadata()
        .map_err(|e| refuse(&format!("cannot be read: {e}")))?;
    if meta.uid() != walker.root && meta.uid() != given.uid {
        return Err(refuse(&format!(
            "is owned by the user {}, neither by root, which runs the command, nor by the \
             service user",
            meta.uid()
        )));
    }
    if !meta.is_file() {
        return Err(refuse("was replaced while the command opened it"));
    }
    if meta.nlink() != 1 {
        return Err(refuse(
            "has a second hard link, which may name a file of root's elsewhere",
        ));
    }
    std::os::unix::fs::fchown(&file, Some(given.uid), Some(given.gid))
        .map_err(|e| refuse(&format!("cannot be given to the service user: {e}")))
}

/// The most bytes of a key the walk reads, far above a PEM key of P-256 or RSA-4096.
const KEY_AT_MOST: u64 = 64 * 1024;

/// A file a command writes or reads for the service user: the directory it lies in, opened by
/// [`open_given`] from `/` with no link followed, its name there, its path for the messages, and
/// the walk that opened it.
pub(crate) struct At {
    dir: OwnedFd,
    name: OsString,
    path: PathBuf,
    walker: Walker,
}

impl At {
    /// The file's path.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// The file `name` beside this one, in the same directory.
    pub(crate) fn beside(&self, name: &OsStr) -> Result<At, String> {
        Ok(At {
            dir: self
                .dir
                .try_clone()
                .map_err(|e| format!("cannot open {}: {e}", self.path.display()))?,
            name: name.to_owned(),
            path: self.path.with_file_name(name),
            walker: self.walker,
        })
    }

    /// Replaces the file by `content` of mode `mode` through its directory, given to the service
    /// user before a byte is written where the walk gives ([`replace_at`]).
    pub(crate) fn replace(&self, content: &[u8], mode: u32) -> Result<(), String> {
        replace_at(
            &self.dir,
            &self.name,
            &self.path,
            content,
            mode,
            self.walker.given().map(|o| (o.uid, o.gid)),
        )
    }

    /// Writes the file, which must not exist, as `content` of mode `mode` through its directory,
    /// given to the service user before a byte is written where the walk gives, and syncs the
    /// directory. A file that exists stays as it is, and one it made but could not write whole is
    /// removed.
    pub(crate) fn write_new(&self, content: &[u8], mode: u32) -> Result<(), String> {
        let owner = self.walker.given().map(|o| (o.uid, o.gid));
        write_new_at(&self.dir, &self.name, &self.path, content, mode, owner)?;
        fsync(&self.dir).map_err(|e| format!("cannot write {}: {e}", self.path.display()))
    }

    /// Creates the file, which must not exist, of mode `mode`, opened with `access`, and gives it
    /// to the service user before a byte is written where the walk gives. It refuses an entry
    /// that exists, a link among them.
    #[cfg_attr(not(feature = "php-hub"), allow(dead_code))]
    pub(crate) fn create_new(&self, access: OFlag, mode: u32) -> Result<File, String> {
        let flags = access | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
        let file = match openat(
            &self.dir,
            self.name.as_os_str(),
            flags,
            Mode::from_bits_truncate(mode),
        ) {
            Ok(file) => File::from(file),
            Err(Errno::EEXIST) => {
                return Err(format!(
                    "{} exists, or a link stands in its place: the command writes no file that \
                     exists and follows no link",
                    self.path.display()
                ));
            }
            Err(e) => return Err(format!("cannot write {}: {e}", self.path.display())),
        };
        if let Some(given) = self.walker.given()
            && let Err(e) = std::os::unix::fs::fchown(&file, Some(given.uid), Some(given.gid))
        {
            let _ = unlinkat(&self.dir, self.name.as_os_str(), UnlinkatFlags::NoRemoveDir);
            return Err(format!(
                "cannot give {} to the service user: {e}",
                self.path.display()
            ));
        }
        Ok(file)
    }

    /// The key in the file where it exists, read for the service user; `None` where it does not
    /// exist. It reads [`KEY_AT_MOST`] bytes at most, and refuses a link, an entry that is no
    /// regular file, and a file with a second hard link. With the service user of the walk, it
    /// refuses a file of root's, naming the `chown` that gives it, and one of a user that is
    /// neither root nor the service user. It refuses a file whose text `serves` refuses. It gives
    /// nothing: the file stays its owner's (SEC-root-gives-what-it-made §4, §5, §6).
    pub(crate) fn read_key(
        &self,
        serves: &dyn Fn(&str) -> Result<(), String>,
    ) -> Result<Option<String>, String> {
        let Some(file) = open_file_at(&self.dir, &self.name, &self.path)? else {
            return Ok(None);
        };
        if let Some(service) = self.walker.service {
            let uid = file
                .metadata()
                .map_err(|e| format!("cannot read {}: {e}", self.path.display()))?
                .uid();
            if uid != service.uid && uid == self.walker.root {
                return Err(format!(
                    "{path} is root's; a command run as root gives the service user no file it \
                     did not make: give it to that user, as `chown {}:{} {path}`",
                    service.uid,
                    service.gid,
                    path = self.path.display()
                ));
            }
            if uid != service.uid {
                return Err(format!(
                    "{} is owned by the user {uid}, neither by root, which runs the command, nor \
                     by the service user",
                    self.path.display()
                ));
            }
        }
        let mut text = String::new();
        #[allow(clippy::disallowed_methods, reason = "bounded to KEY_AT_MOST by take")]
        std::io::Read::read_to_string(&mut std::io::Read::take(&file, KEY_AT_MOST), &mut text)
            .map_err(|e| format!("cannot read {}: {e}", self.path.display()))?;
        serves(&text)?;
        Ok(Some(text))
    }

    /// Puts the file `from` of the same directory in this file's place.
    pub(crate) fn take_from(&self, from: &At) -> Result<(), String> {
        rename_at(&self.dir, &from.name, &self.name).map_err(|e| {
            format!(
                "cannot move {} to {}: {e}",
                from.path.display(),
                self.path.display()
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("imedge-nofollow-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The test's user, which stands for root, or for the service user, or for both.
    fn own() -> u32 {
        nix::unistd::geteuid().as_raw()
    }

    fn own_group() -> u32 {
        nix::unistd::getegid().as_raw()
    }

    /// A group of the test's user besides its own, to which it may give a file of its own
    /// without root, so that a test tells a give by it. `None`, and a notice, where it has none.
    fn other_group() -> Option<u32> {
        let found = nix::unistd::getgroups()
            .unwrap()
            .into_iter()
            .map(nix::unistd::Gid::as_raw)
            .find(|group| *group != own_group() && *group != 0);
        if found.is_none() {
            assert!(
                std::env::var_os("CI").is_none(),
                "the user of CI must have a group besides its own"
            );
            eprintln!(
                "the user of the test has no group besides its own: this test checks nothing"
            );
        }
        found
    }

    /// The walk of a read by a command run as another user than root, which checks no mode.
    fn reading() -> Walker {
        Walker::giving(own(), None)
    }

    /// The walk of a command run as root, the test's user standing for root and for the service
    /// user, whose group is `group`.
    fn giving(group: u32) -> Walker {
        Walker::giving(
            own(),
            Some(ServiceUser {
                uid: own(),
                gid: group,
            }),
        )
    }

    fn gid(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().gid()
    }

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
    }

    /// Puts a directory of the test's user of mode `mode` at `path`, as the service user renames
    /// one inside its own tree into that place: with a file where `holding`.
    fn put(path: &Path, holding: bool, mode: u32) {
        let mut elsewhere = path.as_os_str().to_owned();
        elsewhere.push(".elsewhere");
        let elsewhere = PathBuf::from(elsewhere);
        std::fs::create_dir(&elsewhere).unwrap();
        if holding {
            std::fs::write(elsewhere.join("root's file"), "root's").unwrap();
        }
        std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(mode)).unwrap();
        std::fs::rename(&elsewhere, path).unwrap();
    }

    /// The two passes of a command for the file `file`, which then writes it.
    fn write(file: &Path, walker: Walker) -> Result<(), String> {
        check(&[file], walker, Kept::Renewed)?;
        open_given(file, walker, Kept::Renewed)?.write_new(b"written", 0o600)
    }

    // SEC-root-gives-what-it-made §3, §4, and finding 5 of review 3 of 2026-11-29 (with `--pki
    // /etc/imedge/pki` and no `/etc/imedge`, the migration gave `/etc/imedge` away): the walk
    // gives the directory of the file it made, and the file; a directory further out that it made
    // stays root's, of mode 0755.
    // Verifies: SEC-root-gives-what-it-made, OPS-edges-switch-one-by-one
    #[test]
    fn a_directory_the_walk_made_is_given_and_one_further_out_stays_roots() {
        let Some(group) = other_group() else {
            return;
        };
        let dir = scratch("made");
        let key = dir.join("a/b/pki/node.key");
        write(&key, giving(group)).unwrap();
        for given in [dir.join("a/b/pki"), key.clone()] {
            assert_eq!(gid(&given), group, "{}", given.display());
        }
        for outer in [dir.join("a"), dir.join("a/b")] {
            assert_eq!(
                (gid(&outer), mode(&outer)),
                (own_group(), 0o755),
                "{}",
                outer.display()
            );
        }
        assert_eq!(std::fs::read(&key).unwrap(), b"written");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-gives-what-it-made §3: a directory the walk made gets the mode its caller names,
    // whatever the umask, such as 0777, which a umask of 022 or 002 would narrow, and a dump
    // reader's private directory 0700.
    // Verifies: SEC-root-gives-what-it-made
    #[test]
    fn a_directory_the_walk_made_gets_the_mode_its_caller_names_whatever_the_umask() {
        let dir = scratch("mode");
        let making = Making {
            root: own(),
            mode: 0o777,
        };
        walk_visiting(
            &names(&dir.join("x/y")).unwrap(),
            Some(making),
            &mut |_, _| Ok(()),
        )
        .unwrap()
        .unwrap();
        for made in [dir.join("x"), dir.join("x/y")] {
            assert_eq!(mode(&made), 0o777, "{}", made.display());
        }
        let mut names = ["private"].into_iter().map(|n| Ok(n.to_owned()));
        let walker = Walker::giving(own(), None);
        let (private, _) =
            make_private(&dir, &mut names, OsStr::new("dump.rdb"), 0o700, walker).unwrap();
        assert_eq!(mode(&private), 0o700);
        assert_eq!(mode(&private.join("dump.rdb")), 0o600);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-gives-what-it-made §4, and the backlog entry enroll-gives-a-directory-it-did-not-
    // make: an empty directory of root's that the service user put in the place of a missing one
    // between the passes holds nothing of root's; it is given as one the walk made, and keeps its
    // mode, here 0775. A mode of 0777 is refused (SEC-root-refuses-world-writable-directories).
    // Verifies: SEC-root-gives-what-it-made
    #[test]
    fn an_empty_directory_of_roots_in_place_of_a_missing_one_is_given_and_keeps_its_mode() {
        let Some(group) = other_group() else {
            return;
        };
        let dir = scratch("put-empty");
        let key = dir.join("hub/hub-node.key");
        check(&[&key], giving(group), Kept::Renewed).unwrap();
        put(&dir.join("hub"), false, 0o775);
        open_given(&key, giving(group), Kept::Renewed).unwrap();
        assert_eq!(
            (gid(&dir.join("hub")), mode(&dir.join("hub"))),
            (group, 0o775)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-gives-what-it-made §4: an empty directory of root's that the first pass found is
    // given, as the maintainer decided, and keeps the operator's mode.
    // Verifies: SEC-root-gives-what-it-made
    #[test]
    fn an_empty_directory_of_roots_that_the_first_pass_found_is_given_and_keeps_its_mode() {
        let Some(group) = other_group() else {
            return;
        };
        let dir = scratch("found-empty");
        let hub = dir.join("hub");
        std::fs::create_dir(&hub).unwrap();
        std::fs::set_permissions(&hub, std::fs::Permissions::from_mode(0o750)).unwrap();
        write(&hub.join("hub-node.key"), giving(group)).unwrap();
        assert_eq!((gid(&hub), mode(&hub)), (group, 0o750));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-gives-what-it-made §3, §4: an empty directory of root's further out on the way
    // keeps its mode and stays root's; only the directory of the file is given.
    // Verifies: SEC-root-gives-what-it-made
    #[test]
    fn an_empty_directory_of_roots_further_out_keeps_its_mode_and_stays_roots() {
        let Some(group) = other_group() else {
            return;
        };
        let dir = scratch("further-out");
        let outer = dir.join("a");
        std::fs::create_dir(&outer).unwrap();
        std::fs::set_permissions(&outer, std::fs::Permissions::from_mode(0o751)).unwrap();
        write(&outer.join("hub/hub-node.key"), giving(group)).unwrap();
        assert_eq!((gid(&outer), mode(&outer)), (own_group(), 0o751));
        assert_eq!(gid(&outer.join("hub")), group);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-gives-what-it-made §3: a walk that makes nothing changes no mode and no owner, and
    // neither does the first pass of a command, which checks alone, nor a read through the walk's
    // module, even of an empty directory of root's that the second pass would give.
    // Verifies: SEC-root-gives-what-it-made
    #[test]
    fn a_walk_that_makes_nothing_and_the_first_pass_change_no_mode_and_no_owner() {
        let Some(group) = other_group() else {
            return;
        };
        let dir = scratch("nothing");
        let empty = dir.join("empty");
        std::fs::create_dir(&empty).unwrap();
        std::fs::set_permissions(&empty, std::fs::Permissions::from_mode(0o775)).unwrap();
        let before = (gid(&empty), mode(&empty));
        check(&[&empty.join("hub-node.key")], giving(group), Kept::Renewed).unwrap();
        walk(&names(&empty).unwrap()).unwrap().unwrap();
        assert!(
            read_file(&empty.join("missing"), reading())
                .unwrap()
                .is_none()
        );
        assert_eq!(list(&empty, reading()).unwrap().unwrap(), Vec::new());
        let parent = walk(&names(&dir).unwrap()).unwrap().unwrap();
        open_directory_at(&parent, &empty, giving(group), false, "then").unwrap();
        assert!(
            walk(&names(&dir.join("missing/below")).unwrap())
                .unwrap()
                .is_none()
        );
        assert_eq!((gid(&empty), mode(&empty)), before);
        assert!(!dir.join("missing").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // Review round 1 of ticket 04 of the revision of 2026-12-12, finding 6: run as another user
    // than root, with the files to be another user's (D20), the walk gives nothing, so a
    // directory the second pass would make stays the command's own, which that user cannot write
    // to. The first pass refuses it before anything is made; where the service user is the
    // command's own user, it passes.
    // Verifies: SEC-root-gives-what-it-made
    #[test]
    fn a_missing_directory_that_a_walk_giving_nothing_would_make_for_another_user_is_refused_first()
    {
        let dir = scratch("missing-ungiven");
        let key = dir.join("pki/node.key");
        let other = ServiceUser {
            uid: own() + 1,
            gid: own_group(),
        };
        let ungiven = |service| Walker {
            root: own(),
            service: Some(service),
            gives: false,
            home: None,
        };
        let why = check(&[&key], ungiven(other), Kept::Migrated).unwrap_err();
        assert_eq!(
            why,
            format!(
                "{path} is missing, and a command run as another user than root would make it \
                 its own, which the service user ({uid}:{gid}) cannot write to: make it that \
                 user's first, running `install -d -o {uid} -g {gid} {path}` as root, or run \
                 the command as root",
                path = dir.join("pki").display(),
                uid = other.uid,
                gid = other.gid
            )
        );
        assert!(!dir.join("pki").exists(), "nothing was made");
        let mine = ServiceUser {
            uid: own(),
            gid: own_group(),
        };
        check(&[&key], ungiven(mine), Kept::Migrated).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-gives-what-it-made §5, and the backlog entry enroll-gives-a-directory-it-did-not-
    // make: a directory of root's that holds a file, put in place of a missing one between the
    // passes, is not given; the command refuses it where the service user cannot write to it.
    // Verifies: SEC-root-gives-what-it-made
    #[test]
    fn a_directory_of_roots_that_holds_a_file_put_in_place_between_the_passes_is_not_given() {
        let Some(group) = other_group() else {
            return;
        };
        let dir = scratch("put-full");
        let key = dir.join("hub/hub-node.key");
        check(&[&key], giving(group), Kept::Renewed).unwrap();
        put(&dir.join("hub"), true, 0o755);
        open_given(&key, giving(group), Kept::Renewed).unwrap();
        assert_eq!(gid(&dir.join("hub")), own_group(), "not given");

        // A service user that cannot write to it: another user of the test's group.
        let other = ServiceUser {
            uid: own() + 1,
            gid: own_group(),
        };
        let walker = Walker::giving(own(), Some(other));
        let key2 = dir.join("hub2/hub-node.key");
        check(&[&key2], walker, Kept::Renewed).unwrap();
        put(&dir.join("hub2"), true, 0o755);
        let why = open_given(&key2, walker, Kept::Renewed).err().unwrap();
        assert_eq!(
            why,
            format!(
                "{hub} is owned by {uid}:{gid} with mode 755, which the service user \
                 ({other}:{gid}) cannot write to; the node renews its certificate of the hub \
                 link there as that user: give it the directory, as `chown {other}:{gid} \
                 {hub}`, or name another in [hub-link] or with --pki",
                hub = dir.join("hub2").display(),
                uid = own(),
                gid = own_group(),
                other = other.uid,
            )
        );
        assert_eq!(gid(&dir.join("hub2")), own_group(), "not given");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-gives-what-it-made §1, §2, and the fix of enroll-gives-a-directory-it-did-not-make:
    // the walk counts a directory as root's by the uid the command passed as root's, not by its
    // own; an empty directory of the test's user is not root's where the test passes another uid,
    // and is not given.
    // Verifies: SEC-root-gives-what-it-made
    #[test]
    fn an_empty_directory_of_the_test_user_is_not_roots_where_another_uid_is_roots() {
        let Some(group) = other_group() else {
            return;
        };
        let dir = scratch("other-root");
        let opened = walk(&names(&dir).unwrap()).unwrap().unwrap();
        assert!(owned_and_empty(&opened, own()).unwrap());
        assert!(!owned_and_empty(&opened, own() + 1).unwrap());
        let walker = Walker::giving(
            own() + 1,
            Some(ServiceUser {
                uid: own(),
                gid: group,
            }),
        );
        let hub = dir.join("hub");
        std::fs::create_dir(&hub).unwrap();
        write(&hub.join("hub-node.key"), walker).unwrap();
        assert_eq!(gid(&hub), own_group(), "not given");
        assert_eq!(gid(&hub.join("hub-node.key")), group, "the file it made is");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-gives-what-it-made §6, and the backlog entry
    // enroll-second-pass-does-not-check-write-access-again: the second pass checks the service
    // user's access on the directory it writes through, whatever the first pass found. A
    // directory that the first pass found open to the service user, swapped between the passes
    // for one it cannot write to, is refused, and nothing is written there.
    // Verifies: SEC-root-gives-what-it-made
    #[test]
    fn a_directory_swapped_between_the_passes_for_one_the_service_user_cannot_write_to_is_refused()
    {
        let dir = scratch("swapped-passes");
        let hub = dir.join("hub");
        std::fs::create_dir(&hub).unwrap();
        std::fs::write(hub.join("hub-ca.pem"), "kept").unwrap();
        std::fs::set_permissions(&hub, std::fs::Permissions::from_mode(0o770)).unwrap();
        let walker = Walker::giving(
            own(),
            Some(ServiceUser {
                uid: own() + 1,
                gid: own_group(),
            }),
        );
        let key = hub.join("hub-node.key");
        check(&[&key], walker, Kept::Renewed).unwrap();
        std::fs::rename(&hub, dir.join("hub.first")).unwrap();
        put(&hub, true, 0o750);
        let why = open_given(&key, walker, Kept::Renewed).err().unwrap();
        assert!(
            why.starts_with(&format!("{} is owned by", hub.display()))
                && why.contains("cannot write to"),
            "{why}"
        );
        assert!(!key.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The refusal of the directory `path` of mode `mode`, which every user may write to without
    /// the sticky bit (SEC-root-refuses-world-writable-directories §5).
    fn every_user(path: &Path, mode: u32) -> String {
        format!(
            "{path} has the mode {mode:o}, which lets every user write to it without the sticky \
             bit, so any local user could replace what a command run as root writes below it: \
             run `chmod o-w {path}`, or `chmod +t {path}` where every user must write to it",
            path = path.display()
        )
    }

    fn set_mode(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    // SEC-root-refuses-world-writable-directories §1, §2, §4, and the backlog entry
    // root-writes-in-directories-others-may-write-to: a directory of mode 0777 on the way, or in
    // the file's place, is refused by the first pass before anything is made, and by the second
    // pass on the descriptor it opened. An empty directory of root's of that mode, put in the
    // file's place between the passes, is refused rather than given, and keeps its owner and
    // mode. The sticky bit, as `/tmp` has it, and a group's write pass.
    // Verifies: SEC-root-refuses-world-writable-directories
    #[test]
    fn a_directory_every_user_may_write_to_without_the_sticky_bit_is_refused_on_the_way_and_in_place()
     {
        let Some(group) = other_group() else {
            return;
        };
        let dir = scratch("every-user");
        let open = dir.join("open");
        std::fs::create_dir(&open).unwrap();
        set_mode(&open, 0o777);
        for key in [open.join("hub/hub-node.key"), open.join("hub-node.key")] {
            let why = check(&[&key], giving(group), Kept::Renewed).unwrap_err();
            assert_eq!(why, every_user(&open, 0o777), "{}", key.display());
            let why = open_given(&key, giving(group), Kept::Renewed)
                .err()
                .unwrap();
            assert_eq!(why, every_user(&open, 0o777), "{}", key.display());
        }
        assert_eq!(
            std::fs::read_dir(&open).unwrap().count(),
            0,
            "nothing was made"
        );
        assert_eq!((gid(&open), mode(&open)), (own_group(), 0o777), "not given");

        let hub = dir.join("hub");
        let key = hub.join("hub-node.key");
        check(&[&key], giving(group), Kept::Renewed).unwrap();
        put(&hub, false, 0o777);
        let why = open_given(&key, giving(group), Kept::Renewed)
            .err()
            .unwrap();
        assert_eq!(why, every_user(&hub, 0o777));
        assert_eq!((gid(&hub), mode(&hub)), (own_group(), 0o777), "not given");
        assert!(!key.exists());

        for (name, kept) in [("sticky", 0o1777), ("group", 0o775)] {
            let passed = dir.join(name);
            std::fs::create_dir(&passed).unwrap();
            set_mode(&passed, kept);
            write(&passed.join("hub-node.key"), giving(group)).unwrap();
            write(&passed.join("on-the-way/hub-node.key"), giving(group)).unwrap();
            assert_eq!((gid(&passed), mode(&passed)), (group, kept), "{name}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-refuses-world-writable-directories §2: below a walk, a directory of rrdcached of
    // mode 0777 is refused with and without making, and so is the base of a dump reader's
    // private directory; nothing is given or made.
    // Verifies: SEC-root-refuses-world-writable-directories
    #[test]
    fn the_directories_below_a_walk_are_refused_where_every_user_may_write_to_them() {
        let Some(group) = other_group() else {
            return;
        };
        let dir = scratch("every-user-below");
        let parent = walk(&names(&dir).unwrap()).unwrap().unwrap();
        let open = dir.join("open");
        std::fs::create_dir(&open).unwrap();
        set_mode(&open, 0o777);
        for make in [false, true] {
            let why = open_directory_at(&parent, &open, giving(group), make, "then")
                .err()
                .unwrap();
            assert_eq!(why, every_user(&open, 0o777), "make: {make}");
        }
        assert_eq!(gid(&open), own_group(), "not given");
        let mut names = ["private"].into_iter().map(|n| Ok(n.to_owned()));
        let why = make_private(
            &open,
            &mut names,
            OsStr::new("dump.rdb"),
            0o700,
            giving(group),
        )
        .unwrap_err();
        assert_eq!(why, every_user(&open, 0o777));
        assert!(!open.join("private").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-refuses-world-writable-directories §2, §6, and the maintainer's decision D33 of
    // 2026-12-13: where the command runs as root, a read of a file and a listing refuse a
    // directory of mode 0777 on the way and in place, as the migration reads the PHP node's
    // files. Without the walk of a command run as root, and with the sticky bit, they pass.
    // Verifies: SEC-root-refuses-world-writable-directories
    #[test]
    fn a_read_for_a_command_run_as_root_refuses_a_directory_every_user_may_write_to() {
        let dir = scratch("every-user-read");
        let open = dir.join("open");
        std::fs::create_dir_all(open.join("below")).unwrap();
        std::fs::write(open.join("ca.pem"), "a CA").unwrap();
        std::fs::write(open.join("below/ca.pem"), "a CA").unwrap();
        set_mode(&open, 0o777);
        let root = Walker::giving(
            own(),
            Some(ServiceUser {
                uid: own(),
                gid: own_group(),
            }),
        );
        for path in [open.clone(), open.join("below")] {
            let why = read_file(&path.join("ca.pem"), root).unwrap_err();
            assert_eq!(
                why.to_string(),
                every_user(&open, 0o777),
                "{}",
                path.display()
            );
            let why = list(&path, root).unwrap_err();
            assert_eq!(
                why.to_string(),
                every_user(&open, 0o777),
                "{}",
                path.display()
            );
        }
        for reading in [reading(), Walker::giving(own() + 1, None)] {
            assert!(
                read_file(&open.join("below/ca.pem"), reading)
                    .unwrap()
                    .is_some()
            );
            assert_eq!(list(&open, reading).unwrap().unwrap().len(), 2);
        }
        set_mode(&open, 0o1777);
        assert!(read_file(&open.join("ca.pem"), root).unwrap().is_some());
        assert_eq!(list(&open, root).unwrap().unwrap().len(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-refuses-world-writable-directories §6: a command run as another user than root
    // gives nothing, writes as its own user, and passes a directory of mode 0777.
    // Verifies: SEC-root-refuses-world-writable-directories
    #[test]
    fn a_walk_that_gives_nothing_passes_a_directory_every_user_may_write_to() {
        let dir = scratch("every-user-ungiven");
        let open = dir.join("open");
        std::fs::create_dir(&open).unwrap();
        set_mode(&open, 0o777);
        let mine = ServiceUser {
            uid: own(),
            gid: own_group(),
        };
        let ungiven = Walker {
            root: own(),
            service: Some(mine),
            gives: false,
            home: None,
        };
        write(&open.join("hub/hub-node.key"), ungiven).unwrap();
        write(&open.join("hub-node.key"), Walker::giving(own(), None)).unwrap();
        let parent = walk(&names(&dir).unwrap()).unwrap().unwrap();
        open_directory_at(&parent, &open, ungiven, true, "then").unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The walk of a command run as root where uids other than the test's own stand for root
    /// and for the service user, so that the test's user is a third user.
    fn of_others() -> Walker {
        Walker::giving(
            own() + 1,
            Some(ServiceUser {
                uid: own() + 2,
                gid: own_group(),
            }),
        )
    }

    /// The first directory from `/` to `path` that the test's user owns: the first one a walk of
    /// [`of_others`] refuses. The directories above it are those of the owner of `/`.
    fn first_own(path: &Path) -> PathBuf {
        let mut ancestors: Vec<&Path> = path.ancestors().collect();
        ancestors.reverse();
        ancestors
            .into_iter()
            .find(|dir| std::fs::metadata(dir).unwrap().uid() == own())
            .unwrap()
            .to_owned()
    }

    /// The refusal of the directory `path` of the test's user by a walk of [`of_others`]
    /// (SEC-root-refuses-third-user-directories §5).
    fn third_user(path: &Path) -> String {
        third_user_of(path, own() + 2)
    }

    /// The refusal of the directory `path` of the test's user by a walk of a command run as root
    /// that gives to the service user `service` (SEC-root-refuses-third-user-directories §5).
    pub(crate) fn third_user_of(path: &Path, service: u32) -> String {
        format!(
            "{path} is owned by the user {uid}, neither by root, which runs the command, nor by \
             the service user ({service}), so that user could replace what a command run as \
             root reads or writes below it: name a path whose directories root or the service \
             user owns, or, where this directory serves the command alone, give it to the \
             service user, as `chown {service} {path}`",
            path = path.display(),
            uid = own(),
        )
    }

    // SEC-root-refuses-third-user-directories §1, §2, §5, and the backlog entry
    // root-walks-through-directories-of-a-third-user: a directory of a third user on the way, or
    // in the file's place, is refused by the first pass and by the second, which makes nothing
    // below it. The test's user is that third user; `/tmp` and the directories above the first
    // one of the test's user are those of the owner of `/`, which pass.
    // Verifies: SEC-root-refuses-third-user-directories
    #[test]
    fn a_directory_of_a_third_user_is_refused_on_the_way_and_in_place() {
        let dir = scratch("third-user");
        let mine = first_own(&dir);
        assert_ne!(mine, Path::new("/"), "the test's user owns /");
        // On the way, and in the file's place: the directory of the second key is the first one
        // of the test's user.
        for key in [
            dir.join("hub/hub-node.key"),
            mine.join("imedge-third-user.key"),
        ] {
            let why = check(&[&key], of_others(), Kept::Renewed).unwrap_err();
            assert_eq!(why, third_user(&mine), "{}", key.display());
            let why = open_given(&key, of_others(), Kept::Renewed).err().unwrap();
            assert_eq!(why, third_user(&mine), "{}", key.display());
        }
        assert!(!dir.join("hub").exists(), "nothing was made");
        assert!(
            !mine.join("imedge-third-user.key").exists(),
            "nothing was written"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-refuses-third-user-directories §2: below a walk, a directory of rrdcached that a
    // third user owns is refused with and without making, and so is the base of a dump reader's
    // private directory; nothing is made.
    // Verifies: SEC-root-refuses-third-user-directories
    #[test]
    fn the_directories_below_a_walk_are_refused_where_a_third_user_owns_them() {
        let dir = scratch("third-user-below");
        let parent = walk(&names(&dir).unwrap()).unwrap().unwrap();
        let rrd = dir.join("rrd");
        std::fs::create_dir(&rrd).unwrap();
        for make in [false, true] {
            let why = open_directory_at(&parent, &rrd, of_others(), make, "then")
                .err()
                .unwrap();
            assert_eq!(why, third_user(&rrd), "make: {make}");
        }
        let mut names = ["private"].into_iter().map(|n| Ok(n.to_owned()));
        let why =
            make_private(&rrd, &mut names, OsStr::new("dump.rdb"), 0o700, of_others()).unwrap_err();
        assert_eq!(why, third_user(&first_own(&rrd)));
        assert!(!rrd.join("private").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-refuses-third-user-directories §2, §6: where the command runs as root, a read of
    // a file and a listing refuse a directory of a third user, as the migration and the import
    // read the PHP node's files. A directory of the walk's root or of its service user passes,
    // and so does any directory for a command run as another user.
    // Verifies: SEC-root-refuses-third-user-directories
    #[test]
    fn a_read_for_a_command_run_as_root_refuses_a_directory_of_a_third_user() {
        let dir = scratch("third-user-read");
        std::fs::create_dir_all(dir.join("trust")).unwrap();
        std::fs::write(dir.join("trust/ca.pem"), "a CA").unwrap();
        let mine = first_own(&dir);
        let why = read_file(&dir.join("trust/ca.pem"), of_others()).unwrap_err();
        assert_eq!(why.to_string(), third_user(&mine));
        let why = list(&dir.join("trust"), of_others()).unwrap_err();
        assert_eq!(why.to_string(), third_user(&mine));
        let roots = Walker::giving(
            own(),
            Some(ServiceUser {
                uid: own() + 2,
                gid: own_group(),
            }),
        );
        let service_users = Walker::giving(
            own() + 1,
            Some(ServiceUser {
                uid: own(),
                gid: own_group(),
            }),
        );
        let ungiven = Walker {
            gives: false,
            ..of_others()
        };
        for walker in [roots, service_users, ungiven, reading()] {
            assert!(
                read_file(&dir.join("trust/ca.pem"), walker)
                    .unwrap()
                    .is_some(),
                "{walker:?}"
            );
            assert_eq!(list(&dir.join("trust"), walker).unwrap().unwrap().len(), 1);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-gives-what-it-made §5, and the review of 2026-11-29, findings 1 and 2: a link or a
    // `..` on the way, or a link in place of the entry, is refused, by the first pass and the
    // second, and by each write, read, and give; nothing lands where a link leads.
    // Verifies: SEC-root-gives-what-it-made, OPS-edges-switch-one-by-one
    #[test]
    fn a_link_or_a_parent_step_on_the_way_or_in_place_of_the_entry_is_refused() {
        let dir = scratch("links");
        let walker = giving(own_group());
        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        symlink(&elsewhere, dir.join("pki")).unwrap();
        let key = dir.join("pki/hub-node.key");
        let why = check(&[&key], walker, Kept::Renewed).unwrap_err();
        assert!(why.contains(" is a symbolic link"), "{why}");
        let why = open_given(&key, walker, Kept::Renewed).err().unwrap();
        assert!(why.contains(" is a symbolic link"), "{why}");

        std::fs::create_dir_all(dir.join("svc/a")).unwrap();
        let outside = dir.join("svc/a/../../outside.pem");
        let why = check(&[&outside], walker, Kept::Renewed).unwrap_err();
        assert!(why.contains("holds '..'"), "{why}");
        let why = open_given(&outside, walker, Kept::Renewed).err().unwrap();
        assert!(why.contains("holds '..'"), "{why}");

        std::fs::create_dir(dir.join("hub")).unwrap();
        let shadow = elsewhere.join("shadow");
        std::fs::write(&shadow, "secret").unwrap();
        for name in ["hub-node.key", "state.redb", "imedge-rrd-inventory.jsonl"] {
            symlink(&shadow, dir.join("hub").join(name)).unwrap();
        }
        let at = |name: &str| open_given(&dir.join("hub").join(name), walker, Kept::Renewed);
        let why = at("hub-node.key")
            .unwrap()
            .read_key(&|_| Ok(()))
            .unwrap_err();
        assert!(why.contains("is a symbolic link"), "{why}");
        let why = at("hub-node.key")
            .unwrap()
            .write_new(b"x", 0o600)
            .unwrap_err();
        assert!(why.contains("cannot write"), "{why}");
        let why = at("state.redb")
            .unwrap()
            .create_new(OFlag::O_RDWR, 0o600)
            .unwrap_err();
        assert!(why.contains("a link stands in its place"), "{why}");
        let opened = walk(&names(&dir.join("hub")).unwrap()).unwrap().unwrap();
        let inventory = dir.join("hub/imedge-rrd-inventory.jsonl");
        let why = give_entry(
            &opened,
            OsStr::new("imedge-rrd-inventory.jsonl"),
            &inventory,
            walker,
        )
        .unwrap_err();
        assert!(
            why.contains("is a symbolic link or no regular file"),
            "{why}"
        );
        assert_eq!(std::fs::read(&shadow).unwrap(), b"secret");
        assert_eq!(gid(&shadow), own_group());
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-gives-what-it-made §5, and the review of 2026-11-29, finding 4: a file with a
    // second hard link may name a file of root's elsewhere, a pipe is neither a file nor a
    // directory, and an entry of a third user, neither root nor the service user, is not one the
    // command made; each is refused, by the give of an inventory and by the read of a key.
    // Verifies: SEC-root-gives-what-it-made, OPS-edges-switch-one-by-one
    #[test]
    fn a_second_hard_link_an_entry_neither_file_nor_directory_and_one_of_a_third_user_are_refused()
    {
        let dir = scratch("refused");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o770)).unwrap();
        let opened = walk(&names(&dir).unwrap()).unwrap().unwrap();
        // The test's user is the third: another uid is root's, and another the service user.
        let walker = Walker::giving(
            own() + 2,
            Some(ServiceUser {
                uid: own() + 1,
                gid: own_group(),
            }),
        );
        let give = |name: &str| give_entry(&opened, OsStr::new(name), &dir.join(name), walker);
        std::fs::write(dir.join("inventory"), "").unwrap();
        let why = give("inventory").unwrap_err();
        assert_eq!(
            why,
            format!(
                "{} is owned by the user {}, neither by root, which runs the command, nor by \
                 the service user",
                dir.join("inventory").display(),
                own()
            )
        );
        // The directory of the key is the third user's, too, so the walk refuses the first
        // directory of the test's user before the key is read
        // (SEC-root-refuses-third-user-directories).
        let why = open_given(&dir.join("inventory"), walker, Kept::Renewed)
            .err()
            .unwrap();
        assert_eq!(why, third_user_of(&first_own(&dir), own() + 1));
        // A key of the third user in a directory of the owner of `/` with the sticky bit, the
        // system's temporary directory: the directory passes, and the read refuses the key by
        // its owner.
        let shared = std::env::temp_dir();
        assert_eq!(
            std::fs::metadata(&shared).unwrap().uid(),
            std::fs::metadata("/").unwrap().uid(),
            "the temporary directory is of the owner of /"
        );
        let key = shared.join(format!("imedge-third-user-{}.key", std::process::id()));
        std::fs::write(&key, "a third user's key").unwrap();
        let read = open_given(&key, walker, Kept::Renewed).and_then(|at| at.read_key(&|_| Ok(())));
        std::fs::remove_file(&key).unwrap();
        assert_eq!(
            read.unwrap_err(),
            format!(
                "{} is owned by the user {}, neither by root, which runs the command, nor by \
                 the service user",
                key.display(),
                own()
            )
        );

        // Root's uid stands for the test's own where the owner does not decide.
        let walker = giving(own_group());
        let give = |name: &str| give_entry(&opened, OsStr::new(name), &dir.join(name), walker);
        std::fs::hard_link(dir.join("inventory"), dir.join("other")).unwrap();
        let why = give("inventory").unwrap_err();
        assert!(why.contains("has a second hard link"), "{why}");
        let at = open_given(&dir.join("other"), walker, Kept::Renewed).unwrap();
        let why = at.read_key(&|_| Ok(())).unwrap_err();
        assert!(why.contains("second hard link"), "{why}");
        nix::unistd::mkfifo(&dir.join("pipe"), Mode::from_bits_truncate(0o600)).unwrap();
        let why = give("pipe").unwrap_err();
        assert!(
            why.starts_with(&format!(
                "{} is a symbolic link or no regular file",
                dir.join("pipe").display()
            )),
            "{why}"
        );
        // Review round 1 of ticket 04 of the revision of 2026-12-12, finding 4: the inventory is
        // a file, so a directory in its place is refused too, and stays its owner's.
        std::fs::create_dir(dir.join("directory")).unwrap();
        let before = gid(&dir.join("directory"));
        let why = give("directory").unwrap_err();
        assert!(
            why.starts_with(&format!(
                "{} is a symbolic link or no regular file",
                dir.join("directory").display()
            )),
            "{why}"
        );
        assert_eq!(gid(&dir.join("directory")), before);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-gives-what-it-made §6, and review 1 of ticket 04 of backlog-defects-hygiene,
    // lesser 2: a file read for the service user as a key must parse as a key; one that does not
    // is refused, and stays its owner's.
    // Verifies: SEC-root-gives-what-it-made
    #[test]
    fn a_file_that_is_no_key_is_not_given_and_stays_its_owners() {
        let Some(group) = other_group() else {
            return;
        };
        let dir = scratch("no-key");
        let key = dir.join("hub-node.key");
        std::fs::write(&key, "no key").unwrap();
        let walker = Walker::giving(
            own() + 1,
            Some(ServiceUser {
                uid: own(),
                gid: group,
            }),
        );
        let at = open_given(&key, walker, Kept::Renewed).unwrap();
        let why = at.read_key(&|_| Err("no key".into())).unwrap_err();
        assert_eq!(why, "no key");
        assert_eq!(gid(&key), own_group(), "not given");
        assert_eq!(std::fs::read(&key).unwrap(), b"no key");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-gives-what-it-made §4, §5: an existing key of root's is refused, naming the chown
    // that gives it, and stays root's; the walk gives no file it did not make in this run.
    // Verifies: SEC-root-gives-what-it-made
    #[test]
    fn a_key_of_the_uid_passed_as_roots_is_refused_naming_the_chown_and_stays_its_owners() {
        let dir = scratch("roots-key");
        let key = dir.join("hub-node.key");
        std::fs::write(&key, "root's key").unwrap();
        let service = ServiceUser {
            uid: own() + 1,
            gid: own_group(),
        };
        let walker = Walker::giving(own(), Some(service));
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o770)).unwrap();
        let at = open_given(&key, walker, Kept::Renewed).unwrap();
        let why = at.read_key(&|_| Ok(())).unwrap_err();
        assert_eq!(
            why,
            format!(
                "{key} is root's; a command run as root gives the service user no file it did \
                 not make: give it to that user, as `chown {uid}:{gid} {key}`",
                key = key.display(),
                uid = service.uid,
                gid = service.gid
            )
        );
        let meta = std::fs::metadata(&key).unwrap();
        assert_eq!((meta.uid(), meta.gid()), (own(), own_group()));
        assert_eq!(std::fs::read(&key).unwrap(), b"root's key");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-gives-what-it-made §4, §6: a key of the service user's is read, and stays its
    // owner's.
    // Verifies: SEC-root-gives-what-it-made
    #[test]
    fn a_key_of_the_service_users_is_read_and_stays_its_owners() {
        let Some(group) = other_group() else {
            return;
        };
        let dir = scratch("service-key");
        let key = dir.join("hub-node.key");
        std::fs::write(&key, "the service user's key").unwrap();
        let walker = Walker::giving(
            own() + 1,
            Some(ServiceUser {
                uid: own(),
                gid: group,
            }),
        );
        let at = open_given(&key, walker, Kept::Renewed).unwrap();
        assert_eq!(
            at.read_key(&|_| Ok(())).unwrap().as_deref(),
            Some("the service user's key")
        );
        assert_eq!(gid(&key), own_group(), "stays its owner's");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // The fix of enroll-gives-a-directory-it-did-not-make: a directory counts as one the walk
    // may give its mode, or give away, only where it is of the given user and holds no entry.
    // Verifies: SEC-tokens-name-node-until-switch
    #[test]
    fn a_directory_is_owned_and_empty_only_of_its_user_and_without_entries() {
        let dir = scratch("owned-empty");
        let opened = walk(&names(&dir).unwrap()).unwrap().unwrap();
        assert!(owned_and_empty(&opened, own()).unwrap());
        assert!(!owned_and_empty(&opened, own() + 1).unwrap());
        std::fs::write(dir.join("file"), "x").unwrap();
        assert!(!owned_and_empty(&opened, own()).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // The re-review of 2026-11-29, finding 1: the service user puts a link to a file of root's,
    // such as /etc/shadow, in place of a file root reads, or a link to a directory of root's in
    // place of a directory on the way, or a second hard link. None is read.
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn a_read_follows_no_link_on_the_way_or_in_place_of_the_file() {
        let dir = scratch("read");
        std::fs::create_dir_all(dir.join("secret")).unwrap();
        std::fs::write(dir.join("secret/shadow"), "secret").unwrap();
        std::fs::create_dir_all(dir.join("home/ssl")).unwrap();
        symlink(dir.join("secret/shadow"), dir.join("home/ssl/key.pem")).unwrap();
        let why = read_file(&dir.join("home/ssl/key.pem"), reading()).unwrap_err();
        assert!(why.to_string().contains("is a symbolic link"), "{why}");
        symlink(dir.join("secret"), dir.join("home/trust")).unwrap();
        let why = read_file(&dir.join("home/trust/shadow"), reading()).unwrap_err();
        assert!(why.to_string().contains("is a symbolic link"), "{why}");
        let why = list(&dir.join("home/trust"), reading()).unwrap_err();
        assert!(why.to_string().contains("is a symbolic link"), "{why}");
        std::fs::hard_link(dir.join("secret/shadow"), dir.join("home/ssl/hard.pem")).unwrap();
        let why = read_file(&dir.join("home/ssl/hard.pem"), reading()).unwrap_err();
        assert!(why.to_string().contains("second hard link"), "{why}");
        // A plain file is read, a missing one is none, and a listing names links as links.
        std::fs::write(dir.join("home/ssl/cert.pem"), "cert").unwrap();
        let mut text = String::new();
        read_file(&dir.join("home/ssl/cert.pem"), reading())
            .unwrap()
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "cert");
        assert!(
            read_file(&dir.join("home/ssl/none.pem"), reading())
                .unwrap()
                .is_none()
        );
        assert!(
            read_file(&dir.join("home/none/x.pem"), reading())
                .unwrap()
                .is_none()
        );
        let mut listed = list(&dir.join("home/ssl"), reading()).unwrap().unwrap();
        listed.sort();
        assert_eq!(
            listed,
            [
                (OsString::from("cert.pem"), SFlag::S_IFREG),
                (OsString::from("hard.pem"), SFlag::S_IFREG),
                (OsString::from("key.pem"), SFlag::S_IFLNK),
            ]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // Review round 2 of the fix of decision 43, finding 1: the enrollment, run as root, reads and
    // writes the files of the hub link through the directory it opened. A link the service user
    // puts in place of the pending key is not read, nor a second hard link; a link in place of a
    // file written, or of its staged `.new`, is replaced and its target stays as it was.
    // Verifies: API-node-renews-over-hub-link
    #[test]
    fn a_write_or_read_through_an_opened_directory_follows_no_link() {
        let dir = scratch("at");
        std::fs::create_dir_all(dir.join("pki")).unwrap();
        std::fs::write(dir.join("shadow"), "secret").unwrap();
        let opened = walk(&names(&dir.join("pki")).unwrap()).unwrap().unwrap();
        let at = |name: &str| (OsString::from(name), dir.join("pki").join(name));

        symlink(dir.join("shadow"), dir.join("pki/key.pending")).unwrap();
        let (name, path) = at("key.pending");
        let why = open_file_at(&opened, &name, &path).unwrap_err();
        assert!(why.contains("is a symbolic link"), "{why}");
        std::fs::hard_link(dir.join("shadow"), dir.join("pki/hard.pending")).unwrap();
        let (name, path) = at("hard.pending");
        let why = open_file_at(&opened, &name, &path).unwrap_err();
        assert!(why.contains("second hard link"), "{why}");
        let (name, path) = at("missing");
        assert!(open_file_at(&opened, &name, &path).unwrap().is_none());

        symlink(dir.join("shadow"), dir.join("pki/node.pem")).unwrap();
        symlink(dir.join("shadow"), dir.join("pki/ca.pem.new")).unwrap();
        for file in ["node.pem", "ca.pem"] {
            let (name, path) = at(file);
            replace_at(&opened, &name, &path, b"written", 0o644, None).unwrap();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            assert!(meta.is_file(), "{file}");
            assert_eq!(std::fs::read(&path).unwrap(), b"written");
        }
        assert!(!dir.join("pki/ca.pem.new").exists());
        assert_eq!(std::fs::read(dir.join("shadow")).unwrap(), b"secret");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-walks-named-paths §1, §2, §3, and the backlog entry
    // root-writes-by-path-outside-the-walk: the configuration that `--output` names is written
    // new through the walk. It refuses a file that exists, a link in its place, and a link on the
    // way, and writes nothing where the link leads. Run as root, it refuses a directory every
    // user may write to without the sticky bit, and one of a third user. Run as another user, it
    // passes the former.
    // Verifies: SEC-root-walks-named-paths
    #[test]
    fn a_file_named_by_path_is_written_new_through_the_walk() {
        let dir = scratch("named-new");
        let as_root = giving(own_group());
        let file = dir.join("node.toml");
        // Review round 1 of item A, finding 1: the file gets the group named, here one of the
        // test's user besides its own.
        let group = other_group().unwrap_or_else(own_group);
        write_new_named(&file, b"written", 0o640, group, as_root).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"written");
        assert_eq!(gid(&file), group);
        assert_eq!(mode(&file) & !0o640, 0, "no more than 0640");
        let exists = |path: &Path| {
            format!(
                "{} exists, or a link stands in its place: the command writes no file that \
                 exists and follows no link",
                path.display()
            )
        };
        let why = write_new_named(&file, b"again", 0o640, own_group(), as_root).unwrap_err();
        assert_eq!(why, exists(&file));
        assert_eq!(std::fs::read(&file).unwrap(), b"written", "kept as it was");

        let link = dir.join("link.toml");
        symlink(dir.join("led-to.toml"), &link).unwrap();
        let why = write_new_named(&link, b"x", 0o640, own_group(), reading()).unwrap_err();
        assert_eq!(why, exists(&link));
        assert!(
            !dir.join("led-to.toml").exists(),
            "nothing where the link leads"
        );

        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        symlink(&elsewhere, dir.join("etc")).unwrap();
        let why = write_new_named(
            &dir.join("etc/node.toml"),
            b"x",
            0o640,
            own_group(),
            reading(),
        )
        .unwrap_err();
        assert!(why.contains(" is a symbolic link"), "{why}");
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);

        // Review round 1 of item A, finding 2: a file the call made and failed to give its group,
        // here root's, which the test's user may not give, is removed.
        assert!(
            !nix::unistd::getgroups()
                .unwrap()
                .contains(&nix::unistd::Gid::from_raw(0)),
            "the test's user is no member of root's group"
        );
        let ungiven = dir.join("ungiven.toml");
        let why = write_new_named(&ungiven, b"x", 0o640, 0, reading()).unwrap_err();
        assert!(
            why.starts_with(&format!(
                "cannot give {} to the group 0: ",
                ungiven.display()
            )),
            "{why}"
        );
        assert!(!ungiven.exists(), "the file made is removed");

        let why = write_new_named(
            &dir.join("gone/node.toml"),
            b"x",
            0o640,
            own_group(),
            as_root,
        )
        .unwrap_err();
        assert_eq!(
            why,
            format!(
                "cannot write {}: its directory does not exist",
                dir.join("gone/node.toml").display()
            )
        );

        let open = dir.join("open");
        std::fs::create_dir(&open).unwrap();
        set_mode(&open, 0o777);
        let why = write_new_named(&open.join("node.toml"), b"x", 0o640, own_group(), as_root)
            .unwrap_err();
        assert_eq!(why, every_user(&open, 0o777));
        assert!(!open.join("node.toml").exists());
        write_new_named(&open.join("node.toml"), b"x", 0o640, own_group(), reading()).unwrap();

        let why = write_new_named(
            &dir.join("third.toml"),
            b"x",
            0o640,
            own_group(),
            of_others(),
        )
        .unwrap_err();
        assert_eq!(why, third_user(&first_own(&dir)));
        assert!(!dir.join("third.toml").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-walks-named-paths §1, §2, §4: before the migration writes anything, the check of
    // `--output` refuses a file that exists, a link in its place or on the way, and, run as root,
    // a directory of a third user; it passes a new file and writes nothing.
    // Verifies: SEC-root-walks-named-paths
    #[test]
    fn a_new_file_named_by_path_is_checked_before_anything_is_written() {
        let dir = scratch("named-check");
        let file = dir.join("node.toml");
        check_new_named(&file, giving(own_group())).unwrap();
        assert!(!file.exists(), "nothing was written");
        std::fs::write(&file, "kept").unwrap();
        let why = check_new_named(&file, reading()).unwrap_err();
        assert_eq!(
            why,
            format!("{} exists; it is never replaced", file.display())
        );
        let link = dir.join("link.toml");
        symlink(dir.join("led-to.toml"), &link).unwrap();
        let why = check_new_named(&link, reading()).unwrap_err();
        assert_eq!(
            why,
            format!("{} exists; it is never replaced", link.display())
        );
        symlink(&dir, dir.join("etc")).unwrap();
        let why = check_new_named(&dir.join("etc/new.toml"), reading()).unwrap_err();
        assert!(why.contains(" is a symbolic link"), "{why}");
        let why = check_new_named(&dir.join("new.toml"), of_others()).unwrap_err();
        assert_eq!(why, third_user(&first_own(&dir)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-walks-named-paths §1, §2, §3, §5, and the backlog entry
    // root-writes-by-path-outside-the-walk: the configuration that `hub follow` and `hub accept`
    // change is replaced through the directory the walk opened: a new file beside it with the old
    // one's owner, group, and mode, renamed over it, which leaves no staged file. A link in the
    // file's place, which the command followed before, is refused, naming it, and so is a link on
    // the way. Run as root, a directory every user may write to without the sticky bit, and one
    // of a third user, are refused; the file stays as it was.
    // Verifies: SEC-root-walks-named-paths
    #[test]
    fn a_file_named_by_path_is_replaced_through_the_walk() {
        let dir = scratch("named-replace");
        let as_root = giving(own_group());
        let file = dir.join("node.toml");
        std::fs::write(&file, "old").unwrap();
        set_mode(&file, 0o640);
        // Review round 1 of item A, finding 1: the old file's group, here one of the test's user
        // besides its own, is kept. Its owner is the test's user, since a give of the owner
        // needs root.
        if let Some(group) = other_group() {
            std::os::unix::fs::chown(&file, None, Some(group)).unwrap();
        }
        // Review round 2 of item A, S-2: a setgid bit of the old file, which the test's user may
        // set on its own file of its own group, is not carried over.
        set_mode(&file, 0o2640);
        assert_eq!(mode(&file), 0o2640, "the setgid bit is set");
        let before = std::fs::metadata(&file).unwrap();
        replace_named(&file, b"new", as_root).unwrap();
        let after = std::fs::metadata(&file).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        assert_eq!(after.permissions().mode() & 0o7777, 0o640);
        assert_eq!((after.uid(), after.gid()), (before.uid(), before.gid()));
        assert_ne!(
            after.ino(),
            before.ino(),
            "a new file took the old one's place"
        );
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            1,
            "no staged file"
        );

        let link = dir.join("link.toml");
        symlink(&file, &link).unwrap();
        for walker in [as_root, reading()] {
            let why = replace_named(&link, b"through", walker).unwrap_err();
            assert_eq!(
                why,
                format!(
                    "{} is a symbolic link; the command follows no link in place of the file it \
                     replaces: name the file it leads to",
                    link.display()
                )
            );
        }
        assert_eq!(std::fs::read(&file).unwrap(), b"new", "kept as it was");
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());

        symlink(&dir, dir.join("etc")).unwrap();
        let why = replace_named(&dir.join("etc/node.toml"), b"through", reading()).unwrap_err();
        assert!(why.contains(" is a symbolic link"), "{why}");
        assert_eq!(std::fs::read(&file).unwrap(), b"new", "kept as it was");

        let why = replace_named(&dir.join("gone.toml"), b"x", reading()).unwrap_err();
        assert!(why.starts_with("cannot write "), "{why}");
        assert!(!dir.join("gone.toml").exists());

        let open = dir.join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::write(open.join("node.toml"), "old").unwrap();
        set_mode(&open, 0o777);
        let why = replace_named(&open.join("node.toml"), b"x", as_root).unwrap_err();
        assert_eq!(why, every_user(&open, 0o777));
        assert_eq!(std::fs::read(open.join("node.toml")).unwrap(), b"old");
        replace_named(&open.join("node.toml"), b"x", reading()).unwrap();

        let why = replace_named(&file, b"third", of_others()).unwrap_err();
        assert_eq!(why, third_user(&first_own(&dir)));
        assert_eq!(std::fs::read(&file).unwrap(), b"new", "kept as it was");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // SEC-root-walks-named-paths §5, and review round 2 of item A, S-1: the read of the
    // configuration takes `at_most` bytes at most. A longer file is refused, naming it, rather
    // than read in part; a file of `at_most` bytes is read whole. A link in the file's place is
    // refused, naming it and the file to name instead.
    // Verifies: SEC-root-walks-named-paths
    #[test]
    fn a_file_named_by_path_is_read_through_the_walk_up_to_its_bound() {
        let dir = scratch("named-read");
        let file = dir.join("node.toml");
        std::fs::write(&file, "12345").unwrap();
        let why = read_named(&file, reading(), 4).unwrap_err();
        assert_eq!(why, format!("{} holds more than 4 bytes", file.display()));
        assert_eq!(read_named(&file, reading(), 5).unwrap(), "12345");
        let link = dir.join("link.toml");
        symlink(&file, &link).unwrap();
        let why = read_named(&link, reading(), 5).unwrap_err();
        assert_eq!(
            why,
            format!(
                "{} is a symbolic link; the command follows no link in place of the file it \
                 reads: name the file it leads to",
                link.display()
            )
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
