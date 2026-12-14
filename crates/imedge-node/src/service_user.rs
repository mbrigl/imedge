//! The service user, which runs the node and gets what a command run as root made for it: the
//! migration of a PHP node (`migrate_php`), and the enrollment at the Rust hub
//! ([`crate::enrollment`]) and the commands `csr`, `certificate`, and `trust` with `--hub-link`
//! ([`crate::certificates`]), whose key and certificate the node renews as that user
//! (API-node-renews-over-hub-link).
//!
//! Root is recognised here once ([`given_as`], SEC-root-gives-what-it-made §2). The walk of
//! `crate::no_follow` gives the service user what it made, on the descriptor it opened.

use std::os::fd::OwnedFd;
use std::path::Path;

use nix::sys::stat::{FileStat, fstat};

/// The service user, which runs the node and gets what a command run as root made for it, and
/// its group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServiceUser {
    pub uid: u32,
    pub gid: u32,
}

/// Whom a command run as root trusts beside root in the directories it walks
/// (SEC-root-refuses-third-user-directories §4, SEC-root-walks-named-paths §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AsRoot {
    /// A service user, in every directory: the user of `--owner` for `migrate-php`, its import
    /// step and its `--output` included; the service user `imedge` for `init` and for `hub
    /// follow` and `hub accept`.
    Service(ServiceUser),
    /// The owner of `--home`, from the home down, every other directory being root's:
    /// `import-php`, its `--env-file` and its `--output` included, which has no service user and
    /// gives nothing.
    Home(crate::no_follow::Home),
}

/// The service user that `service` names, or whom else a command run as root trusts beside root,
/// such as the owner of the home that `import-php` reads, where the command runs as root, its
/// effective uid `euid` being 0; none otherwise, where the command gives nothing and `service` is
/// not asked. This is the one comparison of a uid with 0 of the edge's program
/// (SEC-root-gives-what-it-made §2).
///
/// # Errors
/// As `service` fails, which runs only as root.
pub fn given_as<T, E>(euid: u32, service: impl FnOnce() -> Result<T, E>) -> Result<Option<T>, E> {
    if euid == 0 {
        service().map(Some)
    } else {
        Ok(None)
    }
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
        let stat = Self::stat(path, dir)?;
        let bits = if stat.st_uid == self.uid {
            stat.st_mode >> 6
        } else if stat.st_gid == self.gid {
            stat.st_mode >> 3
        } else {
            stat.st_mode
        };
        self.granted(path, &stat, bits, access, then)
    }

    /// [`ServiceUser::may`] for the directory `dir`, which is `path`, once the walk has given it
    /// to the service user with its mode kept: the bits of its owner decide.
    pub(crate) fn may_once_given(
        self,
        path: &Path,
        dir: &OwnedFd,
        access: Access,
        then: &str,
    ) -> Result<(), String> {
        let stat = Self::stat(path, dir)?;
        self.granted(path, &stat, stat.st_mode >> 6, access, then)
    }

    fn stat(path: &Path, dir: &OwnedFd) -> Result<FileStat, String> {
        fstat(dir).map_err(|e| format!("{} cannot be read: {e}", path.display()))
    }

    /// Refuses `path` of `stat` where the permission bits `bits` do not grant `access`.
    fn granted(
        self,
        path: &Path,
        stat: &FileStat,
        bits: u32,
        access: Access,
        then: &str,
    ) -> Result<(), String> {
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
}
