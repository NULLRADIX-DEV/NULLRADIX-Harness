//! A hold on starting the daemon, set while the desktop app installs an update.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The holder's pid, in the data folder; a hold of a gone process counts as none.
#[derive(Debug, Clone)]
pub struct StartHold {
    path: PathBuf,
}

impl StartHold {
    #[must_use]
    pub fn in_dir(dir: &Path) -> Self {
        Self {
            path: dir.join("daemon-hold"),
        }
    }

    /// Holds starts for this process until `release`.
    pub fn hold(&self) -> io::Result<()> {
        fs::write(&self.path, std::process::id().to_string())
    }

    pub fn release(&self) -> io::Result<()> {
        match fs::remove_file(&self.path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    /// The pid of a living holder.
    pub fn holder(&self) -> io::Result<Option<u32>> {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        // a hold file without a pid holds nothing: the updater writes the pid in one go
        Ok(text
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|pid| nullradix_os::process_alive(*pid)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hold_lasts_until_it_is_released_and_dies_with_its_holder() {
        let dir = tempfile::tempdir().unwrap();
        let hold = StartHold::in_dir(dir.path());
        assert_eq!(hold.holder().unwrap(), None);
        hold.hold().unwrap();
        assert_eq!(hold.holder().unwrap(), Some(std::process::id()));
        hold.release().unwrap();
        hold.release().unwrap();
        assert_eq!(hold.holder().unwrap(), None);
        fs::write(dir.path().join("daemon-hold"), (u32::MAX - 1).to_string()).unwrap();
        assert_eq!(hold.holder().unwrap(), None);
        fs::write(dir.path().join("daemon-hold"), "garbage").unwrap();
        assert_eq!(hold.holder().unwrap(), None);
    }
}
