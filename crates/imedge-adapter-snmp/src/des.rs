//! The durable sender state of DES and 3DES privacy. A DES salt is the boots epoch of the sender
//! and a counter; a salt used twice under one key weakens the encryption. async-snmp therefore
//! refuses DES without a boots epoch that the caller persists, and that grows with every start
//! of the node. This module keeps the epoch in a file of the state directory, and moves to the
//! next epoch when the 2^32 salts of one are used up.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use async_snmp::v3::{DesSaltState, PersistedDesSaltState};

/// The file of the epoch, in the state directory.
const FILE: &str = "snmp-des-boots";

/// The current epoch of the node; every DES and 3DES sender shares it.
pub struct DesEpoch {
    path: PathBuf,
    current: Mutex<DesSaltState>,
}

impl DesEpoch {
    /// Starts the next epoch after the one the file records, or the first when there is none,
    /// and records it before any salt of it is used.
    pub fn open(state_dir: &Path) -> io::Result<Self> {
        let path = state_dir.join(FILE);
        let state = match read(&path)? {
            None => DesSaltState::install(|next: &PersistedDesSaltState| write(&path, next)),
            Some(previous) => {
                DesSaltState::restart(previous, |next: &PersistedDesSaltState| write(&path, next))
            }
        }
        .map_err(|e| io::Error::other(format!("{}: {e}", path.display())))?;
        Ok(DesEpoch {
            path,
            current: Mutex::new(state),
        })
    }

    /// The state that senders reserve their salts from.
    pub fn state(&self) -> DesSaltState {
        self.current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Moves to the next epoch once the salts of `exhausted` are used up. A sender that saw the
    /// same exhausted state finds the epoch moved already and moves it no further.
    pub fn advance(&self, exhausted: &DesSaltState) -> io::Result<()> {
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        if current.engine_boots() != exhausted.engine_boots() {
            return Ok(());
        }
        let path = &self.path;
        *current = DesSaltState::restart(current.persisted_state(), |next| write(path, next))
            .map_err(|e| io::Error::other(format!("{}: {e}", path.display())))?;
        Ok(())
    }

    #[cfg(test)]
    fn boots(&self) -> u32 {
        self.state().engine_boots()
    }
}

fn read(path: &Path) -> io::Result<Option<PersistedDesSaltState>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} holds no DES boots epoch", path.display()),
        )
    };
    let boots: u32 = text.trim().parse().map_err(|_| invalid())?;
    PersistedDesSaltState::new(boots)
        .map(Some)
        .map_err(|_| invalid())
}

/// Replaces the file by a new one, so that a crash leaves either epoch, never a torn one, and
/// syncs the directory, so that a power loss cannot bring back the old epoch with the rename
/// undone, and with it salts already used.
fn write(path: &Path, state: &PersistedDesSaltState) -> io::Result<()> {
    let temporary = path.with_extension("new");
    let mut file = fs::File::create(&temporary)?;
    writeln!(file, "{}", state.engine_boots())?;
    file.sync_all()?;
    fs::rename(&temporary, path)?;
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    fs::File::open(directory)?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("imedge-snmp-des-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn every_start_uses_a_new_epoch() {
        let dir = scratch("start");
        assert_eq!(DesEpoch::open(&dir).unwrap().boots(), 1);
        assert_eq!(DesEpoch::open(&dir).unwrap().boots(), 2);
        assert_eq!(DesEpoch::open(&dir).unwrap().boots(), 3);
        assert_eq!(fs::read_to_string(dir.join(FILE)).unwrap(), "3\n");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_exhausted_epoch_moves_once() {
        let dir = scratch("advance");
        let epoch = DesEpoch::open(&dir).unwrap();
        let exhausted = epoch.state();
        epoch.advance(&exhausted).unwrap();
        epoch.advance(&exhausted).unwrap();
        assert_eq!(epoch.boots(), 2, "two senders saw the same exhausted epoch");
        assert_eq!(DesEpoch::open(&dir).unwrap().boots(), 3);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_damaged_file_is_refused() {
        let dir = scratch("damaged");
        fs::write(dir.join(FILE), "many\n").unwrap();
        let error = DesEpoch::open(&dir).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        fs::remove_dir_all(dir).unwrap();
    }
}
