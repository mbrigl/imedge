//! Paths opened from `/` one directory at a time, none through a link or a `..`. The import and
//! the migration of a PHP node, and the enrollment at the Rust hub, run as root in directories the
//! service user owns, which could swap a directory or a file for a link to one of root's while
//! they run; opening each directory by itself with `O_NOFOLLOW`, and the file below the last one,
//! leads such a link nowhere. The enrollment also writes and renames its files through the
//! directory it opened ([`replace_at`], [`rename_at`]), so that a directory swapped for a link
//! after it was opened leads no write elsewhere. The migration and the import still open a few
//! paths by name, as `migrate_php` lists.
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
use nix::sys::stat::{Mode, SFlag, fchmod, fstat, fstatat, mkdirat};
use nix::unistd::{UnlinkatFlags, fsync, geteuid, unlinkat};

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

/// The mode of a directory [`walk_visiting`] makes: its maker's, which others may enter and read.
const DIRECTORY_MODE: Mode = Mode::from_bits_truncate(0o755);

/// Opens the directories `names` from `/`, each by itself and none through a link, and returns
/// the last. With `create`, it makes each one missing, of [`DIRECTORY_MODE`]; without, it
/// returns `None` at the first one missing. It shows `visit` each directory it opened, `/` first,
/// with its path.
pub(crate) fn walk_visiting(
    names: &[OsString],
    create: bool,
    visit: &mut dyn FnMut(&Path, &OwnedFd) -> Result<(), String>,
) -> Result<Option<OwnedFd>, String> {
    walk_making(names, create, visit, &mut |_, _| ())
}

/// [`walk_visiting`], which calls `made` with the parent and the name of each directory it made,
/// before it opens that directory by its name; a test swaps the directory there.
fn walk_making(
    names: &[OsString],
    create: bool,
    visit: &mut dyn FnMut(&Path, &OwnedFd) -> Result<(), String>,
    made: &mut dyn FnMut(&OwnedFd, &OsStr),
) -> Result<Option<OwnedFd>, String> {
    let mut dir = OwnedFd::from(File::open("/").map_err(|e| format!("cannot open /: {e}"))?);
    let mut walked = PathBuf::from("/");
    visit(&walked, &dir)?;
    let flags = OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW;
    for name in names {
        walked.push(name);
        let at = |e: String| format!("{} {e}", walked.display());
        dir = match openat(
            &dir,
            name.as_os_str(),
            flags | OFlag::O_CLOEXEC,
            Mode::empty(),
        ) {
            Ok(next) => next,
            Err(Errno::ENOENT) if create => {
                let making = match mkdirat(&dir, name.as_os_str(), DIRECTORY_MODE) {
                    Ok(()) => true,
                    Err(Errno::EEXIST) => false,
                    Err(e) => return Err(at(format!("cannot be made: {e}"))),
                };
                if making {
                    made(&dir, name);
                }
                let next = open(&dir, name, flags).map_err(at)?;
                // Whatever the umask, so that the service user can pass through. The name is
                // opened again after mkdirat, so another process may have put a directory of its
                // own or of root's there: only a directory of this process's user that holds no
                // entry gets the mode, the one mkdirat made among them.
                if making
                    && owned_and_empty(&next, geteuid().as_raw())
                        .map_err(|e| at(format!("cannot be read: {e}")))?
                {
                    fchmod(&next, DIRECTORY_MODE)
                        .map_err(|e| at(format!("cannot be given its mode: {e}")))?;
                }
                next
            }
            Err(Errno::ENOENT) => return Ok(None),
            Err(e) => return Err(at(why(e))),
        };
        visit(&walked, &dir)?;
    }
    Ok(Some(dir))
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

/// [`walk_visiting`] without a visit.
pub(crate) fn walk(names: &[OsString], create: bool) -> Result<Option<OwnedFd>, String> {
    walk_visiting(names, create, &mut |_, _| Ok(()))
}

/// Opens the directory of `path` from `/`, each directory on the way by itself and none through
/// a link, and returns it with the last name of `path`; `None` where a directory on the way is
/// missing.
pub(crate) fn find_parent(path: &Path) -> Result<Option<(OwnedFd, OsString)>, String> {
    let mut names = names(path)?;
    let name = names.pop().unwrap_or_default();
    Ok(walk(&names, false)?.map(|dir| (dir, name)))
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
/// which may name a file of root's elsewhere.
pub(crate) fn read_file(path: &Path) -> io::Result<Option<File>> {
    let refused = |why: String| io::Error::new(io::ErrorKind::PermissionDenied, why);
    let Some((dir, name)) = find_parent(path).map_err(refused)? else {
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
/// on the way does not exist.
pub(crate) fn list(path: &Path) -> io::Result<Option<Vec<(OsString, SFlag)>>> {
    let refused = |why: String| io::Error::new(io::ErrorKind::PermissionDenied, why);
    let Some(dir) = walk(&names(path).map_err(refused)?, false).map_err(refused)? else {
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

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::os::unix::fs::symlink;

    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("imedge-nofollow-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    // Review 1 of the fix of enroll-gives-a-directory-it-did-not-make: the walk opens a
    // directory it made again by its name, so another process may swap one of its own there
    // first. A directory that holds files keeps its mode; the walk gives its mode only to an
    // empty one of its user's, as the one it made.
    // Verifies: SEC-tokens-name-node-until-switch
    #[test]
    fn a_directory_swapped_in_after_the_walk_made_one_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = scratch("swapped-made");
        let full = dir.join("full");
        std::fs::create_dir(&full).unwrap();
        std::fs::write(full.join("root's file"), "root's").unwrap();
        std::fs::set_permissions(&full, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o7777;
        let mut swap = |parent: &OwnedFd, name: &OsStr| {
            renameat(parent, name, parent, "made").unwrap();
            renameat(parent, "full", parent, name).unwrap();
        };
        let opened = walk_making(
            &names(&dir.join("pki")).unwrap(),
            true,
            &mut |_, _| Ok(()),
            &mut swap,
        )
        .unwrap()
        .unwrap();
        assert!(!owned_and_empty(&opened, geteuid().as_raw()).unwrap());
        assert_eq!(
            mode(&dir.join("pki")),
            0o700,
            "the swapped directory keeps its mode"
        );
        assert!(dir.join("pki/root's file").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // The fix of enroll-gives-a-directory-it-did-not-make: a directory counts as one the walk
    // may give its mode, or the enrollment may give away, only where it is of the given user and
    // holds no entry.
    // Verifies: SEC-tokens-name-node-until-switch
    #[test]
    fn a_directory_is_owned_and_empty_only_of_its_user_and_without_entries() {
        let dir = scratch("owned-empty");
        let opened = walk(&names(&dir).unwrap(), false).unwrap().unwrap();
        let own = geteuid().as_raw();
        assert!(owned_and_empty(&opened, own).unwrap());
        assert!(!owned_and_empty(&opened, own + 1).unwrap());
        std::fs::write(dir.join("file"), "x").unwrap();
        assert!(!owned_and_empty(&opened, own).unwrap());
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
        let why = read_file(&dir.join("home/ssl/key.pem")).unwrap_err();
        assert!(why.to_string().contains("is a symbolic link"), "{why}");
        symlink(dir.join("secret"), dir.join("home/trust")).unwrap();
        let why = read_file(&dir.join("home/trust/shadow")).unwrap_err();
        assert!(why.to_string().contains("is a symbolic link"), "{why}");
        let why = list(&dir.join("home/trust")).unwrap_err();
        assert!(why.to_string().contains("is a symbolic link"), "{why}");
        std::fs::hard_link(dir.join("secret/shadow"), dir.join("home/ssl/hard.pem")).unwrap();
        let why = read_file(&dir.join("home/ssl/hard.pem")).unwrap_err();
        assert!(why.to_string().contains("second hard link"), "{why}");
        // A plain file is read, a missing one is none, and a listing names links as links.
        std::fs::write(dir.join("home/ssl/cert.pem"), "cert").unwrap();
        let mut text = String::new();
        read_file(&dir.join("home/ssl/cert.pem"))
            .unwrap()
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "cert");
        assert!(read_file(&dir.join("home/ssl/none.pem")).unwrap().is_none());
        assert!(read_file(&dir.join("home/none/x.pem")).unwrap().is_none());
        let mut listed = list(&dir.join("home/ssl")).unwrap().unwrap();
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
        let opened = walk(&names(&dir.join("pki")).unwrap(), false)
            .unwrap()
            .unwrap();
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
}
