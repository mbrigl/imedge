//! Changes single settings of a TOML file line by line, so that its comments and its layout stay:
//! the switch of the hub sets the database and the metric store of the hub's configuration, and
//! the socket of the edge node beside it (`docs/plan/hub/22-switch-and-rollback-of-the-hub.md`).
//! It knows tables of plain or dotted names and settings of one line, which is what those files
//! hold where they are changed; the caller parses the result again and compares what it wanted.

/// The name of the table a line opens, such as `store.mysql` of `[store.mysql]`, without blanks
/// and quotes; none for another line, and for an array of tables.
fn table_of(line: &str) -> Option<String> {
    let line = line.trim();
    let line = line.split('#').next().unwrap_or("").trim();
    if line.starts_with("[[") {
        return None;
    }
    let name = line.strip_prefix('[')?.strip_suffix(']')?;
    Some(
        name.chars()
            .filter(|c| !c.is_whitespace() && *c != '"')
            .collect(),
    )
}

/// Whether `line` sets `key`, bare or quoted.
fn sets(line: &str, key: &str) -> bool {
    let line = line.trim_start();
    let rest = line
        .strip_prefix(key)
        .or_else(|| line.strip_prefix(&format!("\"{key}\"")));
    rest.is_some_and(|rest| rest.trim_start().starts_with('='))
}

/// The range of lines of the table `table`: its header line, and the end of its last line.
fn table_lines(lines: &[&str], table: &str) -> Option<(usize, usize)> {
    let start = lines
        .iter()
        .position(|line| table_of(line).as_deref() == Some(table))?;
    let end = lines[start + 1..]
        .iter()
        .position(|line| table_of(line).is_some() || line.trim_start().starts_with("[["))
        .map_or(lines.len(), |at| start + 1 + at);
    Some((start, end))
}

/// The text of `text` with `key` of the table `table` set to `value`: the line that sets it
/// replaced, else a line added after the table's last setting, else the table added at the end.
pub fn set(text: &str, table: &str, key: &str, value: &toml::Value) -> String {
    let line = format!("{key} = {value}");
    let mut lines: Vec<&str> = text.lines().collect();
    let Some((start, end)) = table_lines(&lines, table) else {
        let mut text = text.to_owned();
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        return format!("{text}\n[{table}]\n{line}\n");
    };
    if let Some(at) = (start + 1..end).find(|at| sets(lines[*at], key)) {
        lines[at] = &line;
    } else {
        let last = (start + 1..end)
            .rev()
            .find(|at| {
                let trimmed = lines[*at].trim();
                !trimmed.is_empty() && !trimmed.starts_with('#')
            })
            .unwrap_or(start);
        lines.insert(last + 1, &line);
    }
    joined(&lines)
}

/// The text of `text` without the line that sets `key` of the table `table`, where one does.
pub fn remove(text: &str, table: &str, key: &str) -> String {
    let mut lines: Vec<&str> = text.lines().collect();
    if let Some((start, end)) = table_lines(&lines, table)
        && let Some(at) = (start + 1..end).find(|at| sets(lines[*at], key))
    {
        lines.remove(at);
    }
    joined(&lines)
}

fn joined(lines: &[&str]) -> String {
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "# the hub\n[node]\nuuid = \"x\"\n\n[store]\nbackend = \"mysql\"\n\
                        [store.mysql]\n# the copy\ndatabase = \"imedge_shadow\"\nuser = \"hub\"\n\
                        \n[icinga.api]\nurl = \"https://i\"\n";

    // The switch of the hub changes one setting and keeps every other line, its comments
    // among them.
    #[test]
    fn a_setting_changes_its_own_line_alone() {
        let text = set(FILE, "store.mysql", "database", &"imedge".into());
        assert_eq!(
            text,
            FILE.replace("database = \"imedge_shadow\"", "database = \"imedge\"")
        );
        let added = set(
            FILE,
            "store.mysql",
            "socket",
            &"/run/mysqld/mysqld.sock".into(),
        );
        assert!(
            added.contains("user = \"hub\"\nsocket = \"/run/mysqld/mysqld.sock\"\n\n[icinga.api]"),
            "{added}"
        );
        let table = set(FILE, "icinga", "store_uuid", &"u".into());
        assert!(
            table.ends_with("\n[icinga]\nstore_uuid = \"u\"\n"),
            "{table}"
        );
        let gone = remove(FILE, "store.mysql", "user");
        assert_eq!(gone, FILE.replace("user = \"hub\"\n", ""));
        let untouched = remove(FILE, "icinga", "user");
        assert_eq!(untouched, FILE);
        let parsed: toml::Table = toml::from_str(&table).unwrap();
        assert_eq!(parsed["icinga"]["store_uuid"].as_str(), Some("u"));
        assert_eq!(parsed["icinga"]["api"]["url"].as_str(), Some("https://i"));
    }
}
