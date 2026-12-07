//! What the integration tests share.
#![allow(dead_code, reason = "each test uses a part")]

use std::ops::{Deref, DerefMut};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Child, Command};

/// A process the test started, killed and reaped when it is dropped while it runs, as on a panic
/// of the test, so that no process outlives its test. A run killed from outside, such as by a
/// timeout's SIGKILL, skips the drop and leaves the process running.
pub struct Running(Option<Child>);

impl Running {
    /// Starts `command`.
    pub fn start(command: &mut Command) -> Self {
        Running(Some(command.spawn().unwrap()))
    }

    /// The process, which the test ends itself from here on.
    pub fn into_child(mut self) -> Child {
        self.0.take().expect("a process not yet handed out")
    }
}

impl Deref for Running {
    type Target = Child;
    fn deref(&self) -> &Child {
        self.0.as_ref().expect("a process not yet handed out")
    }
}

impl DerefMut for Running {
    fn deref_mut(&mut self) -> &mut Child {
        self.0.as_mut().expect("a process not yet handed out")
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// The name and id of the group a file created in `dir` gets: a group the test may give a file
/// to, standing in for the group `imedge` of the service.
pub fn own_group(dir: &Path) -> (String, u32) {
    let probe = dir.join("group-probe");
    std::fs::write(&probe, "").unwrap();
    let gid = std::fs::metadata(&probe).unwrap().gid();
    std::fs::remove_file(&probe).unwrap();
    let groups = std::fs::read_to_string("/etc/group").unwrap();
    let name = groups
        .lines()
        .find_map(|line| {
            let fields: Vec<&str> = line.split(':').collect();
            (fields.get(2) == Some(&gid.to_string().as_str())).then(|| fields[0].to_owned())
        })
        .unwrap_or_else(|| panic!("no group of id {gid} in /etc/group"));
    (name, gid)
}

/// The name and id of the user the test runs as, standing in for the user `imedge` of the
/// service.
pub fn own_user(dir: &Path) -> (String, u32) {
    let probe = dir.join("user-probe");
    std::fs::write(&probe, "").unwrap();
    let uid = std::fs::metadata(&probe).unwrap().uid();
    std::fs::remove_file(&probe).unwrap();
    let users = std::fs::read_to_string("/etc/passwd").unwrap();
    let name = users
        .lines()
        .find_map(|line| {
            let fields: Vec<&str> = line.split(':').collect();
            (fields.get(2) == Some(&uid.to_string().as_str())).then(|| fields[0].to_owned())
        })
        .unwrap_or_else(|| panic!("no user of id {uid} in /etc/passwd"));
    (name, uid)
}

/// The name and id of a group of the test's user other than the one its files get, where it has
/// one: the group a test sees a file given to, since a user that is not root cannot give a file
/// to another user.
pub fn other_group(dir: &Path) -> Option<(String, u32)> {
    let (_, own) = own_group(dir);
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let groups = status.lines().find_map(|l| l.strip_prefix("Groups:"))?;
    let gid = groups
        .split_whitespace()
        .filter_map(|g| g.parse::<u32>().ok())
        .find(|&g| g != own)?;
    let names = std::fs::read_to_string("/etc/group").unwrap();
    names.lines().find_map(|line| {
        let fields: Vec<&str> = line.split(':').collect();
        (fields.get(2) == Some(&gid.to_string().as_str())).then(|| (fields[0].to_owned(), gid))
    })
}
