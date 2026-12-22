//! The durable sender state of DES and 3DES privacy moved to `proto-snmp` with the client
//! (ARC-protocol-crates-beside-the-core §15); the node names its state directory in `Settings`.
//! Its tests stay here and run against the crate's epoch through the crate's hooks for tests.

#[cfg(test)]
use std::fs;
#[cfg(test)]
use std::io;
#[cfg(test)]
use std::path::PathBuf;

#[cfg(test)]
use proto_snmp::testing::{DesEpoch, FILE};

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
