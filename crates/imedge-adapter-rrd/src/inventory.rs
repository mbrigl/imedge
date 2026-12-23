//! The inventory of the RRD files of a metric store: which file holds which measured instance,
//! and its data sources in the order of the file. It lives in memory and in a file of JSON lines
//! beside the data directory, one line per file written and one per file deleted, so that a node
//! that starts again writes into the files it created.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::os::fd::AsFd;
use std::path::Path;

use imedge_app::text::printable;
use nix::errno::Errno;
use nix::fcntl::{OFlag, openat, renameat};
use nix::sys::stat::{Mode, SFlag, fstat};
use nix::unistd::{UnlinkatFlags, unlinkat};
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
    /// the files it holds now, through its directory opened by its path ([`Inventory::open_in`]).
    pub fn open(path: &Path) -> io::Result<Self> {
        let dir = match path.parent() {
            Some(dir) if !dir.as_os_str().is_empty() => dir,
            _ => Path::new("."),
        };
        let flags = OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC;
        let dir = nix::fcntl::open(dir, flags, Mode::empty())?;
        Inventory::open_in(&dir, path)
    }

    /// Opens the inventory `path`, the entry of the directory `dir` by its last name, as
    /// [`Inventory::open`] does, and reads and writes it and its temporary copy through `dir`
    /// alone. It follows no link in place of the file or of its copy: the migration runs as root
    /// in the store of the service user, which could put one there, or swap the store's path for
    /// a link (OPS-edges-switch-one-by-one §2, SEC-root-commands-walk-and-give §15).
    pub fn open_in(dir: &impl AsFd, path: &Path) -> io::Result<Self> {
        let name = path.file_name().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} names no file", path.display()),
            )
        })?;
        let compacted = path.with_extension("tmp");
        let compacted = compacted.file_name().unwrap_or(name);
        let open = |name: &OsStr, flags: OFlag, mode: u32| {
            openat(
                dir,
                name,
                flags | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
                Mode::from_bits_truncate(mode),
            )
            .map(File::from)
            .map_err(io::Error::from)
        };
        let mut entries = HashMap::new();
        // Non-blocking, so that a FIFO in its place cannot hold the open; it is refused below.
        match open(name, OFlag::O_RDONLY | OFlag::O_NONBLOCK, 0) {
            Ok(file) => {
                // A second hard link is no matter here: the read parses lines alone, and the
                // rewrite below renames a new file into the name, so the other name is never
                // written, as a store copied with `cp -al` keeps it.
                regular(&file, path)?;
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
                            eprintln!("{}", dropped_warning(path, number + 1, &e));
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
        {
            // A copy left behind is removed, a link too, and the new one is made afresh.
            match unlinkat(dir, compacted, UnlinkatFlags::NoRemoveDir) {
                Ok(()) | Err(Errno::ENOENT) => {}
                Err(e) => return Err(e.into()),
            }
            let flags = OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL;
            let mut out = open(compacted, flags, 0o666)?;
            for entry in entries.values() {
                out.write_all(to_line(&Line::Written(entry.clone()))?.as_bytes())?;
            }
            out.sync_all()?;
        }
        renameat(dir, compacted, dir, name)?;
        let file = open(
            name,
            OFlag::O_WRONLY | OFlag::O_APPEND | OFlag::O_NONBLOCK,
            0,
        )?;
        // Another process may have put an entry in the copy's place between the rename and the
        // open: only the regular file of a single link it made is appended to.
        regular_and_single(&file, path)?;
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

/// The refusal of the inventory `path` for `why`.
fn refused(path: &Path, why: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        printable(&format!("{} {why}", path.display())),
    )
}

/// Refuses `file`, opened as the inventory `path`, where it is no regular file, so that the
/// migration, run as root in the service user's store, waits on no FIFO; returns its status.
fn regular(file: &File, path: &Path) -> io::Result<nix::sys::stat::FileStat> {
    let stat = fstat(file)?;
    if stat.st_mode & SFlag::S_IFMT.bits() != SFlag::S_IFREG.bits() {
        return Err(refused(path, "is no regular file"));
    }
    Ok(stat)
}

/// Refuses `file`, opened as the inventory `path` to append to, where it is no regular file or
/// has a second hard link, so that the migration writes into no file another name holds.
fn regular_and_single(file: &File, path: &Path) -> io::Result<()> {
    if regular(file, path)?.st_nlink != 1 {
        return Err(refused(path, "has a second hard link"));
    }
    Ok(())
}

/// The line with its newline, so that one write appends it whole.
fn to_line(line: &Line) -> io::Result<String> {
    let mut text = serde_json::to_string(line).map_err(io::Error::other)?;
    text.push('\n');
    Ok(text)
}

/// The warning that the partly written line `number` of the inventory at `path` is dropped. The
/// migration opens the inventory as root in a store the service user registered, so the path
/// goes through [`printable`] before it reaches root's terminal.
fn dropped_warning(path: &Path, number: usize, error: &serde_json::Error) -> String {
    printable(&format!(
        "<4>imedge: {}:{number}: a partly written last line is dropped: {error}",
        path.display()
    ))
}

#[cfg(test)]
mod tests {
    use std::fs::{self, OpenOptions};

    use super::*;

    // Review 6 of 2026-11-29, should-fix 1, its "other output in the migration path": the
    // migration opens the inventory of a store the service user registered, so the warning of a
    // partly written last line writes the escape sequences of its path out.
    #[test]
    fn the_warning_of_a_dropped_line_writes_out_control_characters() {
        let path = Path::new("/var/lib/imedge/s\u{1b}]52;c;cm0gLXJmIC8K\u{7}\u{9b}2J/inventory");
        let error = serde_json::from_str::<serde_json::Value>("{\"uuid").unwrap_err();
        let warning = dropped_warning(path, 3, &error);
        assert!(
            warning.starts_with(
                "<4>imedge: /var/lib/imedge/s\\x1b]52;c;cm0gLXJmIC8K\\x07\\x9b2J/inventory:3: a partly"
            ),
            "{warning:?}"
        );
        assert!(!warning.chars().any(|c| c.is_control()), "{warning:?}");
    }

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

    // The review of 2026-11-29: the migration opens the inventory as root in the store of the
    // service user, which could put a link in place of the inventory or of its temporary copy.
    // The inventory follows neither: it refuses a link in place of itself, and makes its copy
    // afresh where a link stands, so the file the link names keeps its content.
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn the_inventory_follows_no_link_in_place_of_itself_or_its_copy() {
        let dir =
            std::env::temp_dir().join(format!("imedge-inventory-link-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inventory.jsonl");
        let elsewhere = dir.join("elsewhere");
        fs::write(&elsewhere, "kept\n").unwrap();
        std::os::unix::fs::symlink(&elsewhere, path.with_extension("tmp")).unwrap();
        let mut inventory = Inventory::open(&path).unwrap();
        inventory.insert(entry(1)).unwrap();
        drop(inventory);
        assert_eq!(fs::read_to_string(&elsewhere).unwrap(), "kept\n");
        assert_eq!(Inventory::open(&path).unwrap().len(), 1);
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
        assert!(Inventory::open(&path).is_err());
        assert_eq!(fs::read_to_string(&elsewhere).unwrap(), "kept\n");
        assert!(
            fs::symlink_metadata(&path)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    // The reviews of rounds 1 and 2 of ticket 04 of the revision of 2026-12-12: the service user
    // may put a FIFO in place of the inventory, which the inventory refuses before it reads, and
    // a FIFO does not hold its open. A second hard link, as a store copied with `cp -al` holds,
    // is read, and the other name keeps its content, since the inventory is rewritten as a new
    // file renamed into its name.
    // Verifies: OPS-edges-switch-one-by-one, SEC-root-commands-walk-and-give
    #[test]
    fn a_fifo_in_place_of_the_inventory_is_refused_and_a_second_hard_link_keeps_its_content() {
        let dir =
            std::env::temp_dir().join(format!("imedge-inventory-kind-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inventory.jsonl");
        nix::unistd::mkfifo(&path, Mode::from_bits_truncate(0o600)).unwrap();
        let why = Inventory::open(&path).err().expect("a FIFO is refused");
        assert!(why.to_string().contains("is no regular file"), "{why}");
        fs::remove_file(&path).unwrap();
        let elsewhere = dir.join("elsewhere");
        let line = to_line(&Line::Written(entry(1))).unwrap();
        fs::write(&elsewhere, &line).unwrap();
        fs::hard_link(&elsewhere, &path).unwrap();
        let mut inventory = Inventory::open(&path).unwrap();
        assert_eq!(inventory.len(), 1);
        inventory.insert(entry(2)).unwrap();
        drop(inventory);
        assert_eq!(fs::read_to_string(&elsewhere).unwrap(), line);
        assert_eq!(Inventory::open(&path).unwrap().len(), 2);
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
