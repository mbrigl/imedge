//! The PHP hub's MySQL database, read through the `mysql` client as a program, so that neither
//! the migration of an edge node nor the comparison of the shadow operation needs a library of
//! MySQL. It only reads.
//!
//! Mirrors im-edge/inventory-feature@5701d2b: the table datanode of the
//! central schema and its columns db_stream_position and db_stream_error.

use std::process::Command;

use imedge_domain::StreamPosition;
use uuid::Uuid;

/// How the `mysql` client reaches the hub's database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubDatabase {
    /// The client program, `mysql` by default.
    pub program: String,
    /// The arguments before the client's own, such as `--defaults-file=<file>`.
    pub options: Vec<String>,
    /// The name of the database, `imedge` by default.
    pub database: String,
}

impl Default for HubDatabase {
    fn default() -> Self {
        HubDatabase {
            program: "mysql".into(),
            options: Vec::new(),
            database: "imedge".into(),
        }
    }
}

/// What the hub stored of a node's change stream in its table `datanode`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubPosition {
    /// `db_stream_position`: the position up to which the hub wrote the node's stream.
    pub position: StreamPosition,
    /// `db_stream_error`: the error that stopped the node's stream; none while it flows.
    pub error: Option<String>,
}

impl HubDatabase {
    /// The rows `sql` selects, each a list of its values, NULL as none.
    ///
    /// # Errors
    /// When the client cannot start or fails, with what it wrote to its standard error.
    pub fn query(&self, sql: &str) -> Result<Vec<Vec<Option<String>>>, String> {
        let output = Command::new(&self.program)
            .args(&self.options)
            .args(["--batch", "--skip-column-names"])
            .arg(&self.database)
            .arg("-e")
            .arg(sql)
            .output()
            .map_err(|e| format!("{}: {e}", self.program))?;
        if !output.status.success() {
            return Err(format!(
                "{}: {}",
                self.program,
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(|line| line.split('\t').map(unescape).collect())
            .collect())
    }

    /// The position the hub stored for the node `node`, and the error that stopped its stream;
    /// none where the hub holds no row of the node.
    ///
    /// # Errors
    /// When the query fails, or the hub's row holds no position.
    pub fn stream_position(&self, node: Uuid) -> Result<Option<HubPosition>, String> {
        let rows = self.query(&format!(
            "SELECT db_stream_position, db_stream_error FROM datanode WHERE uuid = UNHEX('{}')",
            node.simple()
        ))?;
        let Some(row) = rows.into_iter().next() else {
            return Ok(None);
        };
        match row.as_slice() {
            [Some(position), error] => {
                let position = position.parse().map_err(|_| {
                    format!("datanode.db_stream_position of {node} is '{position}', no position")
                })?;
                Ok(Some(HubPosition {
                    position,
                    error: error.clone(),
                }))
            }
            _ => Err(format!("the row of {node} in datanode: {row:?}")),
        }
    }
}

/// A value of the client's batch output: NULL as none, its escapes undone.
fn unescape(value: &str) -> Option<String> {
    if value == "NULL" {
        return None;
    }
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('0') => out.push('\0'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    const NODE: Uuid = Uuid::from_u128(0x8d3b_1f60_2c4e_4b7a_a1d9_5e6f_7a8b_9c0d);

    /// A client in `dir` that writes its arguments beside it and prints `output`, exiting with
    /// `status`.
    fn client(dir: &Path, output: &str, status: u8) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let program = dir.join("mysql");
        // A child of its own writes the client: a file this process held open for writing
        // could pass to a child another test forks meanwhile, and running it would then fail
        // with ETXTBSY (Text file busy).
        let wrote = std::process::Command::new("sh")
            .args([
                "-c",
                "printf '%s' \"$1\" > \"$2\" && chmod 0755 \"$2\"",
                "sh",
            ])
            .arg(format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.args\"\nprintf '{output}'\n\
                 echo 'access denied' >&2\nexit {status}\n"
            ))
            .arg(&program)
            .status()
            .unwrap();
        assert!(wrote.success());
        program
    }

    fn database(program: &Path) -> HubDatabase {
        HubDatabase {
            program: program.to_str().unwrap().into(),
            options: vec!["--defaults-file=/etc/imedge/hub.cnf".into()],
            database: "hub".into(),
        }
    }

    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn the_position_the_hub_stored_for_a_node_is_read_from_datanode() {
        let dir = std::env::temp_dir().join(format!("imedge-hub-db-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let program = client(&dir.join("flows"), "1795287600123-4\\tNULL\\n", 0);
        let read = database(&program).stream_position(NODE).unwrap();
        assert_eq!(
            read,
            Some(HubPosition {
                position: StreamPosition {
                    ms: 1_795_287_600_123,
                    seq: 4
                },
                error: None,
            })
        );
        let args = std::fs::read_to_string(dir.join("flows/mysql.args")).unwrap();
        let args: Vec<&str> = args.lines().collect();
        assert_eq!(
            &args[..4],
            &[
                "--defaults-file=/etc/imedge/hub.cnf",
                "--batch",
                "--skip-column-names",
                "hub"
            ]
        );
        assert!(
            args[5].contains("FROM datanode") && args[5].contains(&NODE.simple().to_string()),
            "{args:?}"
        );

        let stopped = client(&dir.join("stopped"), "17-0\\tDuplicate\\\\tkey\\n", 0);
        let read = database(&stopped).stream_position(NODE).unwrap().unwrap();
        assert_eq!(read.error.as_deref(), Some("Duplicate\tkey"));

        let none = client(&dir.join("none"), "", 0);
        assert_eq!(database(&none).stream_position(NODE).unwrap(), None);

        let denied = client(&dir.join("denied"), "", 1);
        let error = database(&denied).stream_position(NODE).unwrap_err();
        assert!(error.contains("access denied"), "{error}");

        let garbled = client(&dir.join("garbled"), "soon\\tNULL\\n", 0);
        let error = database(&garbled).stream_position(NODE).unwrap_err();
        assert!(error.contains("'soon'"), "{error}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
