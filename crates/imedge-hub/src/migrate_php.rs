//! The import of a PHP node of the role all-in-one, which the PHP hub is where it polls as well:
//! the hub's part into a configuration of `imedge-hub`, and the edge's part, by the edge's program
//! `imedge import-php --beside-hub`, into a configuration of `imedge`
//! (ARC-roles-by-composition §3; `docs/plan/hub/22-switch-and-rollback-of-the-hub.md`).
//!
//! The edge keeps the PHP node's UUID and name, since the targets, the stream position, and the
//! metric stores of the central database name that node; the hub takes a new UUID and the name
//! `<name>-hub`. The hub runs in MySQL mode (DAT-hub-optionally-on-php-mysql), with the password
//! of the PHP node's inventory feature in a file of its own: in shadow operation on a copy of the
//! PHP node's database, which `php.toml` names for `imedge-hub switch`; the switch moves it onto
//! that database and gives it the PHP node's metric store of Icinga performance data, which the
//! edge's part leaves out. The hub crate does not depend on the edge's
//! (ARC-roles-by-composition §5), so it runs the edge's program.

use std::path::PathBuf;

use uuid::Uuid;

use crate::switch::{json, read_php_hub, replace};

/// What the import reads and writes.
#[derive(Debug, Clone)]
pub struct Options {
    /// The home directory of the PHP node's user.
    pub home: PathBuf,
    /// The environment files of the PHP node's unit, passed to the edge's program.
    pub env_files: Vec<PathBuf>,
    /// The hub's configuration file to write; refused where it exists.
    pub output: PathBuf,
    /// The file whose `[store.mysql]` names the PHP node's database, for the switch and the
    /// comparison; refused where it exists.
    pub php_output: PathBuf,
    /// The database of the shadow operation, a copy of the PHP node's on the same server, which
    /// the hub's configuration names until the switch.
    pub shadow_database: String,
    /// The edge's configuration file to write; refused where it exists.
    pub edge_output: PathBuf,
    /// The file of the database password to write, mode 0600; refused where it exists.
    pub password_file: PathBuf,
    /// The edge's program.
    pub edge_program: PathBuf,
    /// The hub's state directory and admin socket, written into its configuration.
    pub state_directory: PathBuf,
    pub admin_socket: PathBuf,
}

/// The settings of the server and the database of a PDO data source name of MySQL, such as
/// `mysql:unix_socket=/run/mysqld/mysqld.sock;dbname=imedge` or
/// `mysql:host=db;port=3306;dbname=imedge;charset=utf8mb4`.
fn parsed_dsn(dsn: &str) -> Result<toml::Table, String> {
    let rest = dsn
        .strip_prefix("mysql:")
        .ok_or_else(|| format!("the data source name '{dsn}' is no MySQL one"))?;
    let mut table = toml::Table::new();
    for part in rest.split(';').filter(|p| !p.trim().is_empty()) {
        let (key, value) = part
            .split_once('=')
            .ok_or_else(|| format!("the data source name '{dsn}' has a part without a value"))?;
        let (key, value) = (key.trim(), value.trim());
        match key {
            "unix_socket" => table.insert("socket".into(), value.into()),
            "host" => table.insert("host".into(), value.into()),
            "port" => table.insert(
                "port".into(),
                toml::Value::Integer(
                    value
                        .parse::<u16>()
                        .map_err(|e| format!("the port '{value}': {e}"))?
                        .into(),
                ),
            ),
            "dbname" => table.insert("database".into(), value.into()),
            "charset" => None,
            other => {
                return Err(format!(
                    "the data source name '{dsn}' names '{other}', which the hub has no place for"
                ));
            }
        };
    }
    if !table.contains_key("database") {
        return Err(format!("the data source name '{dsn}' names no dbname"));
    }
    Ok(table)
}

/// The user and the group of those names, where both exist; none else, so that the file stays
/// with the user that runs the import.
fn owned_by(user: &str, group: &str) -> Option<(u32, u32)> {
    let user = nix::unistd::User::from_name(user).ok().flatten()?;
    let group = nix::unistd::Group::from_name(group).ok().flatten()?;
    Some((user.uid.as_raw(), group.gid.as_raw()))
}

/// A new UUID of the kernel's, as `imedge init` takes one.
fn kernel_uuid() -> Result<Uuid, String> {
    let failed = |e: String| format!("the kernel gave no UUID: {e}");
    std::fs::read_to_string("/proc/sys/kernel/random/uuid")
        .map_err(|e| failed(e.to_string()))?
        .trim()
        .parse()
        .map_err(|e: uuid::Error| failed(e.to_string()))
}

/// Writes the edge's configuration of the PHP node by the edge's program.
fn edge_part(options: &Options) -> Result<(), String> {
    let output = std::process::Command::new(&options.edge_program)
        .arg("import-php")
        .arg("--beside-hub")
        .arg("--home")
        .arg(&options.home)
        .args(
            options
                .env_files
                .iter()
                .flat_map(|f| [std::ffi::OsStr::new("--env-file"), f.as_os_str()]),
        )
        .output()
        .map_err(|e| format!("cannot run {}: {e}", options.edge_program.display()))?;
    if output.status.success() {
        replace(
            &options.edge_output,
            &output.stdout,
            0o640,
            owned_by("root", "imedge"),
        )
    } else {
        Err(format!(
            "{} import-php --beside-hub failed: {}",
            options.edge_program.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// The hub's configuration for the shadow operation on `mysql`, the copy.
fn hub_text(
    options: &Options,
    php: &crate::switch::PhpHub,
    mysql: toml::Table,
) -> Result<String, String> {
    let mut node = toml::Table::new();
    node.insert("uuid".into(), kernel_uuid()?.to_string().into());
    node.insert("name".into(), format!("{}-hub", php.name).into());
    node.insert("role".into(), "hub".into());
    let mut hub = toml::Table::new();
    hub.insert(
        "state_directory".into(),
        options.state_directory.display().to_string().into(),
    );
    hub.insert(
        "admin_socket".into(),
        options.admin_socket.display().to_string().into(),
    );
    let mut store = toml::Table::new();
    store.insert("backend".into(), "mysql".into());
    store.insert("mysql".into(), mysql.into());
    let mut config = toml::Table::new();
    config.insert("node".into(), node.into());
    config.insert("hub".into(), hub.into());
    config.insert("store".into(), store.into());
    // The shadow operation writes no file of the PHP node's metric store of Icinga performance
    // data; the switch names it.
    let text = format!(
        "# Written by imedge-hub migrate-php from the PHP node {} ({}) of the role all-in-one, for\n\
         # the shadow operation on the copy {}; its edge part is {}.\n{}",
        php.name,
        php.uuid,
        options.shadow_database,
        options.edge_output.display(),
        toml::to_string(&config).map_err(|e| e.to_string())?
    );
    Ok(text)
}

/// Imports the PHP node of `options.home`, and says what it wrote.
///
/// # Errors
/// Where the PHP node has no inventory feature, its data source name is none the hub reads, an
/// output exists, or the edge's program fails; the hub's files are removed again then.
pub fn migrate(options: &Options) -> Result<Vec<String>, String> {
    for path in [
        &options.output,
        &options.php_output,
        &options.edge_output,
        &options.password_file,
    ] {
        if path.exists() {
            return Err(format!(
                "{} exists; the import replaces no file",
                path.display()
            ));
        }
    }
    let php = read_php_hub(&options.home)?;
    let inventory_path = options.home.join(".imedge/feature/inventory.json");
    let inventory = json(&inventory_path).map_err(|e| {
        format!("{e}: the PHP node holds no hub part, its inventory feature, to import")
    })?;
    let setting = |key: &str| {
        inventory[key]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("{}: no {key}", inventory_path.display()))
    };
    let mut production = parsed_dsn(&setting("dsn")?)?;
    production.insert("user".into(), setting("username")?.into());
    production.insert(
        "password_file".into(),
        options.password_file.display().to_string().into(),
    );
    let mut mysql = production.clone();
    mysql.insert("database".into(), options.shadow_database.clone().into());
    let mut php_file = toml::Table::new();
    php_file.insert(
        "store".into(),
        toml::Table::from_iter([("mysql".to_owned(), production.into())]).into(),
    );
    let text = hub_text(options, &php, mysql)?;
    let php_text = format!(
        "# Written by imedge-hub migrate-php: the PHP node's database, for imedge-hub switch.\n{}",
        toml::to_string(&php_file).map_err(|e| e.to_string())?
    );
    crate::config::HubConfig::parse(&text, &options.output).map_err(|e| e.to_string())?;
    let mut password = setting("password")?;
    password.push('\n');
    let hub_user = owned_by("imedge-hub", "imedge-hub");
    replace(&options.password_file, &password, 0o600, hub_user)?;
    let written = replace(
        &options.output,
        &text,
        0o640,
        owned_by("root", "imedge-hub"),
    )
    .and_then(|()| {
        replace(
            &options.php_output,
            &php_text,
            0o640,
            owned_by("root", "imedge-hub"),
        )
    })
    .and_then(|()| edge_part(options));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&options.output);
        let _ = std::fs::remove_file(&options.php_output);
        let _ = std::fs::remove_file(&options.password_file);
        return Err(e);
    }
    Ok(vec![
        format!(
            "wrote {} of the hub, on the copy {} for the shadow operation, with the password in \
             {}, and {}, which names the PHP node's database for imedge-hub switch",
            options.output.display(),
            options.shadow_database,
            options.password_file.display(),
            options.php_output.display()
        ),
        format!(
            "wrote {} of the edge node {} ({}), without the hub-only features and the metric \
             store of Icinga performance data; start it once the switch stopped the PHP node",
            options.edge_output.display(),
            php.name,
            php.uuid
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_data_source_name_of_the_php_node_names_the_server_and_the_database() {
        let socket = parsed_dsn("mysql:unix_socket=/run/mysqld/mysqld.sock;dbname=imedge").unwrap();
        assert_eq!(socket["socket"].as_str(), Some("/run/mysqld/mysqld.sock"));
        assert_eq!(socket["database"].as_str(), Some("imedge"));
        let host = parsed_dsn("mysql:host=db;port=3307;dbname=x;charset=utf8mb4").unwrap();
        assert_eq!(host["host"].as_str(), Some("db"));
        assert_eq!(host["port"].as_integer(), Some(3307));
        assert!(parsed_dsn("pgsql:host=db;dbname=x").is_err());
        assert!(parsed_dsn("mysql:host=db").is_err());
        assert!(parsed_dsn("mysql:host=db;dbname=x;sslmode=y").is_err());
    }
}
