//! The service user, which runs the node, and the hand-over of what a command run as root wrote
//! for it: the migration of a PHP node (`migrate_php`), and the enrollment at the Rust hub
//! ([`crate::enrollment`]) and the commands `csr`, `certificate`, and `trust` with `--hub-link`
//! through its walk ([`crate::certificates`]), whose key and certificate the node renews as that
//! user (API-node-renews-over-hub-link).
//!
//! Such a command runs as root in directories the service user owns, which could swap a file or
//! a directory there for a link to one of root's. So [`hand_over`] opens each directory on the
//! way from `/` by itself with `O_NOFOLLOW` and changes the owner of what it opened.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use nix::fcntl::OFlag;
use nix::sys::stat::{SFlag, fstat};

use crate::no_follow::{find_parent, kind_at, open};

/// The service user, which runs the node and gets what a command run as root wrote, and its
/// group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServiceUser {
    pub uid: u32,
    pub gid: u32,
}

/// Gives each path of `handed` to the user `uid` and the group `gid`. It opens every directory
/// on the way from `/` by itself with `O_NOFOLLOW`, and changes the owner of what it opened, so a
/// link the service user put in place of a directory or a file leads it nowhere. It goes on past
/// a path it refuses and returns how many entries it gave.
///
/// # Errors
/// Naming each path it refused, a line each: a link or a `..` on the way or in place of the
/// path; a file with a second hard link; an entry neither a file nor a directory, or owned by
/// neither root nor `uid`; and a failure to open or change one.
pub fn hand_over(handed: &[PathBuf], uid: u32, gid: u32) -> Result<usize, String> {
    let mut given = 0;
    let mut refused = Vec::new();
    let owner = ServiceUser { uid, gid };
    for path in handed {
        match open_parent(path).and_then(|(dir, name)| owner.give(&dir, &name, path)) {
            Ok(()) => given += 1,
            Err(why) => refused.push(why),
        }
    }
    if refused.is_empty() {
        Ok(given)
    } else {
        Err(refused.join("\n"))
    }
}

/// Opens the directory of `path` from `/`, each directory on the way by itself and none through
/// a link, and returns it with the last name of `path`.
fn open_parent(path: &Path) -> Result<(OwnedFd, OsString), String> {
    find_parent(path)?.ok_or_else(|| format!("{} does not exist", path.display()))
}

/// What the service user needs of a directory.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    /// To enter it, on the way to a store or to the files of the hub link.
    Enter,
    /// To make, write, and remove its files: a store, a directory of its rrdcached, or one the
    /// node renews its certificate of the hub link in.
    Write,
}

impl ServiceUser {
    /// Refuses the directory `dir`, which is `path`, where the service user lacks `access` to it,
    /// as the permission bits of its owner, its group, or others grant it, and tells the operator
    /// `then`. It counts the service user's own group alone. rrdcached, which the migration
    /// starts with that user and group, runs without supplementary groups. The node, which systemd
    /// starts with `User=imedge`, also holds that user's supplementary groups, so for the node
    /// this check is stricter than needed: it refuses a directory open to such a group alone.
    pub(crate) fn may(
        self,
        path: &Path,
        dir: &OwnedFd,
        access: Access,
        then: &str,
    ) -> Result<(), String> {
        let stat = fstat(dir).map_err(|e| format!("{} cannot be read: {e}", path.display()))?;
        let bits = if stat.st_uid == self.uid {
            stat.st_mode >> 6
        } else if stat.st_gid == self.gid {
            stat.st_mode >> 3
        } else {
            stat.st_mode
        };
        let (needed, what) = match access {
            Access::Enter => (0o1, "enter"),
            Access::Write => (0o7, "write to"),
        };
        if bits & needed == needed {
            return Ok(());
        }
        Err(format!(
            "{} is owned by {}:{} with mode {:o}, which the service user ({}:{}) cannot {what}; \
             {then}",
            path.display(),
            stat.st_uid,
            stat.st_gid,
            stat.st_mode & 0o7777,
            self.uid,
            self.gid
        ))
    }

    /// Gives the entry `name` of the directory `dir`, which is `path`.
    fn give(self, dir: &OwnedFd, name: &OsStr, path: &Path) -> Result<(), String> {
        let refuse = |why: &str| format!("{} {why}", path.display());
        // A first look without opening it: a link, a device, or a pipe is never opened.
        let kind = kind_at(dir, name).map_err(|e| refuse(&format!("cannot be read: {e}")))?;
        if kind != SFlag::S_IFREG && kind != SFlag::S_IFDIR {
            return Err(refuse(
                "is a symbolic link or no file or directory; a command run as root follows no \
                 link and gives nothing but files and directories to the service user",
            ));
        }
        let flags = OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_NOCTTY;
        let file = File::from(open(dir, name, flags).map_err(|e| refuse(&e))?);
        let meta = file
            .metadata()
            .map_err(|e| refuse(&format!("cannot be read: {e}")))?;
        if meta.uid() != 0 && meta.uid() != self.uid {
            return Err(refuse(&format!(
                "is owned by the user {}, neither by root, which runs the command, nor by the \
                 service user",
                meta.uid()
            )));
        }
        if meta.is_file() {
            if meta.nlink() != 1 {
                return Err(refuse(
                    "has a second hard link, which may name a file of root's elsewhere",
                ));
            }
        } else if !meta.is_dir() {
            return Err(refuse("was replaced while the command opened it"));
        }
        std::os::unix::fs::fchown(&file, Some(self.uid), Some(self.gid))
            .map_err(|e| refuse(&format!("cannot be given to the service user: {e}")))
    }
}
