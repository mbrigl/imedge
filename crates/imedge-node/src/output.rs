//! The configuration a command writes to the file that `--output` names: `init`, `import-php`,
//! and `migrate-php`. The file is written new, never replacing one, through the walk of
//! `crate::no_follow`, which follows no link on the way or in the file's place. Run as root, the
//! command refuses a directory on the way that every user may write to without the sticky bit,
//! or that a user owns whom it does not trust there (SEC-root-commands-walk-and-give). The file
//! stays the command's own user's, readable by the group of the service.

use std::path::Path;

use crate::no_follow::{self, Walker};
use crate::service_user::AsRoot;

/// The mode of the file: its owner's, and readable by the group of the service, since the
/// configuration may hold credentials.
const MODE: u32 = 0o640;

/// Refuses `path` for the configuration where a file or a link stands there, or where its
/// directory is refused, before the command writes anything. `root` is the command's effective
/// uid, and `as_root` whom it trusts beside root where it runs as root
/// (`crate::service_user::given_as`).
///
/// # Errors
/// Naming the file or the directory, and why.
pub fn check(path: &Path, root: u32, as_root: Option<AsRoot>) -> Result<(), String> {
    no_follow::check_new_named(path, Walker::of(root, as_root))
}

/// Writes `text` to the new file `path`, of mode 0640 and the group `gid`, as [`check`] decides
/// for `root` and `as_root`. A file that exists, or a link in its place, stays as it is; a file
/// this call made and could not write whole is removed.
///
/// # Errors
/// Naming the file or the directory, and why.
pub fn write(
    path: &Path,
    text: &str,
    gid: u32,
    root: u32,
    as_root: Option<AsRoot>,
) -> Result<(), String> {
    no_follow::write_new_named(path, text.as_bytes(), MODE, gid, Walker::of(root, as_root))
}
