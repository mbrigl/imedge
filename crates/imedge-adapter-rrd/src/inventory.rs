//! The inventory of the RRD files of a metric store: which file holds which measured instance,
//! and its data sources in the order of the file. It lives in memory and in a file of JSON lines
//! beside the data directory, one line per file written and one per file deleted, so that a node
//! that starts again writes into the files it created.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A measured instance: the target, the metric, and the instance.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Instance {
    pub device: String,
    pub metric: String,
    pub instance: Option<String>,
}

/// An RRD file of the store.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub uuid: Uuid,
    /// Relative to the data directory.
    pub filename: String,
    #[serde(flatten)]
    pub instance: Instance,
    /// The tags of the instance, as JSON text.
    pub tags: String,
    /// The data sources in the order of the file: the name in the file and the name of the value
    /// it holds.
    pub data_sources: Vec<(String, String)>,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Line {
    Written(Entry),
    Deleted { deleted: String },
}

/// The inventory of one metric store.
pub struct Inventory {
    file: File,
    entries: HashMap<Instance, Entry>,
}

impl Inventory {
    /// Opens the inventory at `path`, creating it where it does not exist, and rewrites it with
    /// the files it holds now.
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut entries = HashMap::new();
        match File::open(path) {
            Ok(file) => {
                // No outside input: the node alone writes this file, and rewrites it below with
                // one line per file of the store, so it holds those and the changes since.
                #[allow(
                    clippy::disallowed_methods,
                    reason = "the node's own file, rewritten on open"
                )]
                let lines = BufReader::new(file)
                    .lines()
                    .collect::<io::Result<Vec<_>>>()?;
                let last = lines.len().saturating_sub(1);
                for (number, line) in lines.iter().enumerate() {
                    if line.trim().is_empty() {
                        continue;
                    }
                    let parsed: Line = match serde_json::from_str(line) {
                        Ok(parsed) => parsed,
                        // A node that stopped while it wrote leaves a part of its last line;
                        // the file of that line is found again by its name on its next update.
                        Err(e) if number == last => {
                            eprintln!(
                                "<4>imedge: {}:{}: a partly written last line is dropped: {e}",
                                path.display(),
                                number + 1
                            );
                            continue;
                        }
                        Err(e) => {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                format!("{}:{}: {e}", path.display(), number + 1),
                            ));
                        }
                    };
                    match parsed {
                        Line::Written(entry) => {
                            entries.insert(entry.instance.clone(), entry);
                        }
                        Line::Deleted { deleted } => entries.retain(|_, e| e.filename != deleted),
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let compacted = path.with_extension("tmp");
        {
            let mut out = File::create(&compacted)?;
            for entry in entries.values() {
                out.write_all(to_line(&Line::Written(entry.clone()))?.as_bytes())?;
            }
            out.sync_all()?;
        }
        fs::rename(&compacted, path)?;
        let file = OpenOptions::new().append(true).open(path)?;
        Ok(Inventory { file, entries })
    }

    pub fn get(&self, instance: &Instance) -> Option<&Entry> {
        self.entries.get(instance)
    }

    /// The file of that name.
    pub fn by_filename(&self, filename: &str) -> Option<&Entry> {
        self.entries.values().find(|e| e.filename == filename)
    }

    /// Every file the inventory holds.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.values()
    }

    /// Records a file, replacing the one of its instance.
    pub fn insert(&mut self, entry: Entry) -> io::Result<()> {
        self.file
            .write_all(to_line(&Line::Written(entry.clone()))?.as_bytes())?;
        self.entries.insert(entry.instance.clone(), entry);
        Ok(())
    }

    /// Drops the file of that name; true where the inventory held it.
    pub fn remove(&mut self, filename: &str) -> io::Result<bool> {
        let before = self.entries.len();
        self.entries.retain(|_, e| e.filename != filename);
        if self.entries.len() == before {
            return Ok(false);
        }
        let line = to_line(&Line::Deleted {
            deleted: filename.to_owned(),
        })?;
        self.file.write_all(line.as_bytes())?;
        Ok(true)
    }

    /// Names the device that is the UUID `from` of every file by `to` instead, such as a target
    /// named by its UUID once its address is known; returns how many files it renamed. Each file
    /// is written as deleted and then written anew, so that a restart finds it under `to` alone.
    /// A file whose instance under `to` holds another file already keeps its name, so that
    /// neither file loses its entry, and the inventory logs both.
    pub fn readdress(&mut self, from: Uuid, to: &str) -> io::Result<usize> {
        let named: Vec<Entry> = self
            .entries
            .values()
            .filter(|e| e.instance.device.parse::<Uuid>().is_ok_and(|u| u == from))
            .cloned()
            .collect();
        let mut renamed = 0;
        for entry in named {
            let mut moved = entry.clone();
            moved.instance.device = to.to_owned();
            if let Some(held) = self.entries.get(&moved.instance) {
                eprintln!(
                    "<4>imedge: the RRD file {} of {} is not named by {to}: {} measures that \
                     instance already",
                    entry.filename, entry.instance.device, held.filename
                );
                continue;
            }
            self.remove(&entry.filename)?;
            self.insert(moved)?;
            renamed += 1;
        }
        Ok(renamed)
    }

    /// How many files the inventory holds.
    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

/// The line with its newline, so that one write appends it whole.
fn to_line(line: &Line) -> io::Result<String> {
    let mut text = serde_json::to_string(line).map_err(io::Error::other)?;
    text.push('\n');
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(n: u8) -> Entry {
        Entry {
            uuid: Uuid::from_bytes([n; 16]),
            filename: format!("{n:02x}/{n}.rrd"),
            instance: Instance {
                device: "192.0.2.1:161".into(),
                metric: "if_traffic".into(),
                instance: Some(n.to_string()),
            },
            tags: "[]".into(),
            data_sources: vec![("ifInOctets".into(), "ifInOctets".into())],
        }
    }

    #[test]
    fn the_inventory_holds_its_files_across_a_restart() {
        let dir = std::env::temp_dir().join(format!("imedge-inventory-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inventory.jsonl");
        {
            let mut inventory = Inventory::open(&path).unwrap();
            inventory.insert(entry(1)).unwrap();
            inventory.insert(entry(2)).unwrap();
            assert!(inventory.remove(&entry(1).filename).unwrap());
            assert!(!inventory.remove("nothing.rrd").unwrap());
        }
        let inventory = Inventory::open(&path).unwrap();
        assert_eq!(inventory.len(), 1);
        assert_eq!(inventory.get(&entry(2).instance), Some(&entry(2)));
        assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 1);
        drop(inventory);
        // A partly written last line is dropped; one before the last refuses the file.
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(b"{\"uuid\":\"0101").unwrap();
        drop(file);
        assert_eq!(Inventory::open(&path).unwrap().len(), 1);
        fs::write(&path, "{broken\n{}\n").unwrap();
        assert!(Inventory::open(&path).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_device_named_anew_keeps_its_files_across_a_restart() {
        let dir = std::env::temp_dir().join(format!("imedge-readdress-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inventory.jsonl");
        // A device text of another case still names the UUID.
        let uuid = "6B1C0000-0000-4000-8000-000000000011";
        {
            let mut inventory = Inventory::open(&path).unwrap();
            for n in 1..=2 {
                let mut e = entry(n);
                e.instance.device = uuid.into();
                inventory.insert(e).unwrap();
            }
            inventory.insert(entry(3)).unwrap();
            let upper: Uuid = uuid.parse().unwrap();
            assert_eq!(inventory.readdress(upper, "192.0.2.1:161").unwrap(), 2);
            assert_eq!(inventory.readdress(upper, "192.0.2.1:161").unwrap(), 0);
        }
        let mut inventory = Inventory::open(&path).unwrap();
        assert_eq!(inventory.len(), 3);
        for n in 1..=3 {
            assert_eq!(inventory.get(&entry(n).instance), Some(&entry(n)));
        }
        // The review of ticket 21: a file whose instance holds another file under the address
        // keeps its name rather than replace that file's entry.
        let mut clash = entry(3);
        clash.uuid = Uuid::from_bytes([9; 16]);
        clash.filename = "09/9.rrd".into();
        clash.instance.device = uuid.into();
        inventory.insert(clash.clone()).unwrap();
        assert_eq!(
            inventory
                .readdress(uuid.parse().unwrap(), "192.0.2.1:161")
                .unwrap(),
            0
        );
        assert_eq!(inventory.len(), 4);
        assert_eq!(inventory.get(&clash.instance), Some(&clash));
        assert_eq!(inventory.get(&entry(3).instance), Some(&entry(3)));
        fs::remove_dir_all(&dir).unwrap();
    }
}
