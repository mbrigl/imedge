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
