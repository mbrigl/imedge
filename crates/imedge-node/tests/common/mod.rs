//! What the integration tests share.

use std::os::unix::fs::MetadataExt;
use std::path::Path;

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
#[allow(dead_code)]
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
#[allow(dead_code)]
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
