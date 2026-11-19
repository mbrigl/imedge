//! The package: the service `imedge` of type notify runs this program, and the socket directory of
//! today exists for it (the constraints of docs/SPECIFICATION.md).
//!
//! LICENSE-PENDING(im-edge/node@65f829b): interface — service name, user, and socket directory of the
//! PHP node's package.

use std::path::Path;

fn packaging(file: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../packaging")
        .join(file);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn unit_value<'a>(unit: &'a str, key: &str) -> Option<&'a str> {
    unit.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
}

#[test]
fn the_service_is_imedge_of_type_notify_and_runs_this_program() {
    let unit = packaging("imedge.service");
    assert_eq!(unit_value(&unit, "Type"), Some("notify"));
    assert_eq!(unit_value(&unit, "NotifyAccess"), Some("main"));
    assert_eq!(
        unit_value(&unit, "ExecStart"),
        Some(
            format!(
                "/usr/bin/imedge run --config {}",
                imedge_node::config::DEFAULT_PATH
            )
            .as_str()
        )
    );
    assert_eq!(unit_value(&unit, "User"), Some("imedge"));
    let spec = packaging("imedge-node-rust.spec");
    assert!(spec.contains("%{buildroot}%{_unitdir}/imedge.service"));
    assert!(spec.contains("%{buildroot}%{_bindir}/imedge\n"));
}

#[test]
fn the_socket_directory_of_today_is_created_for_the_service_user() {
    let socket_dir = Path::new(imedge_node::config::DEFAULT_SOCKET)
        .parent()
        .unwrap();
    assert_eq!(socket_dir, Path::new("/run/imedge"));
    let tmpfiles = packaging("imedge.tmpfiles");
    let entry = tmpfiles
        .lines()
        .find(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
        .unwrap();
    let fields: Vec<&str> = entry.split_whitespace().collect();
    assert_eq!(
        fields[..5],
        ["d", "/run/imedge", "0755", "imedge", "imedge"]
    );
}
