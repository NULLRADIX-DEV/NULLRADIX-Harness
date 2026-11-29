//! The file swap of a restore, guarded by a marker written before the first move.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Suffix of the replaced database while a restore swaps files.
const ASIDE: &str = "before-restore";
/// Suffix of the marker naming a swap under way.
const MARKER: &str = "restoring";

fn beside(database: &Path, suffix: &str) -> PathBuf {
    let mut name = database.file_name().unwrap_or_default().to_owned();
    name.push(".");
    name.push(suffix);
    database.with_file_name(name)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// The log of `path`; it belongs to that file and moves with it.
fn wal_of(path: &Path) -> PathBuf {
    with_suffix(path, "-wal")
}

/// The shared memory index of `path`; SQLite builds it again from the file and its log.
fn shm_of(path: &Path) -> PathBuf {
    with_suffix(path, "-shm")
}

fn aside_of(database: &Path) -> PathBuf {
    beside(database, ASIDE)
}

fn marker_of(database: &Path) -> PathBuf {
    beside(database, MARKER)
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn present(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Moves `from` and its log to `to`; the index is dropped.
fn move_with_log(from: &Path, to: &Path) -> io::Result<()> {
    remove_if_present(&shm_of(from))?;
    fs::rename(from, to)?;
    if present(&wal_of(from))? {
        fs::rename(wal_of(from), wal_of(to))?;
    }
    Ok(())
}

fn remove_with_sidecars(path: &Path) -> io::Result<()> {
    remove_if_present(&shm_of(path))?;
    remove_if_present(&wal_of(path))?;
    remove_if_present(path)
}

/// Brings the database aside back; without one the database in place is the old one.
fn put_back(database: &Path) -> io::Result<()> {
    let aside = aside_of(database);
    if !present(&aside)? {
        return Ok(());
    }
    remove_with_sidecars(database)?;
    move_with_log(&aside, database)
}

/// Puts `staged` in place of the closed `database`; the old file and its log stay aside.
///
/// `note` is kept in the marker until [`finish_swap`] or [`swap_back`] and comes back from
/// [`settle_interrupted_swap`] after a crash. Any failure puts the old database back.
pub fn swap_in(database: &Path, staged: &Path, note: &str) -> io::Result<()> {
    let aside = aside_of(database);
    remove_with_sidecars(&aside)?;
    nullradix_os::write_private(&marker_of(database), note.as_bytes())?;
    let moved = if present(database)? {
        move_with_log(database, &aside)
    } else {
        Ok(())
    };
    let swapped = moved.and_then(|()| fs::rename(staged, database));
    if let Err(error) = swapped {
        put_back(database)?;
        remove_if_present(&marker_of(database))?;
        return Err(error);
    }
    Ok(())
}

/// Brings the old database back after the swapped one failed to open.
pub fn swap_back(database: &Path) -> io::Result<()> {
    put_back(database)?;
    remove_if_present(&marker_of(database))
}

/// Drops the old database once the swapped one opened; the marker goes first.
pub fn finish_swap(database: &Path) -> io::Result<()> {
    remove_if_present(&marker_of(database))?;
    remove_with_sidecars(&aside_of(database))
}

/// Ends the swap like [`finish_swap`] but keeps the old database and its log as `kept`.
pub fn keep_aside(database: &Path, kept: &Path) -> io::Result<()> {
    remove_with_sidecars(kept)?;
    let aside = aside_of(database);
    if present(&aside)? {
        move_with_log(&aside, kept)?;
    }
    remove_if_present(&marker_of(database))
}

/// What a swap left behind when the daemon starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Interrupted {
    Nothing,
    /// An old file of a finished swap was left aside and is removed now.
    Leftover,
    /// The swap stopped before the new file arrived; the old database is back.
    PutBack {
        note: String,
    },
    /// The new database is in place; opening it decides, then [`finish_swap`] or [`swap_back`].
    Swapped {
        note: String,
    },
}

/// Settles what a swap left behind; called before the database opens.
pub fn settle_interrupted_swap(database: &Path) -> io::Result<Interrupted> {
    let marker = marker_of(database);
    let aside = aside_of(database);
    if !present(&marker)? {
        if present(&aside)? || present(&wal_of(&aside))? {
            remove_with_sidecars(&aside)?;
            return Ok(Interrupted::Leftover);
        }
        return Ok(Interrupted::Nothing);
    }
    let note = fs::read_to_string(&marker)?;
    if present(&aside)? && present(database)? {
        return Ok(Interrupted::Swapped { note });
    }
    swap_back(database)?;
    Ok(Interrupted::PutBack { note })
}

/// Whether a swap is under way or was cut short; no new database may be created then.
pub fn swap_marked(database: &Path) -> io::Result<bool> {
    present(&marker_of(database))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        fs::write(path, text).unwrap();
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn a_swap_moves_the_old_file_with_its_log_and_finishing_drops_both() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        let staged = dir.path().join("restore.db");
        write(&database, "old");
        write(&wal_of(&database), "old log");
        write(&shm_of(&database), "index");
        write(&staged, "new");
        swap_in(&database, &staged, "note").unwrap();
        assert_eq!(read(&database), "new");
        assert_eq!(read(&aside_of(&database)), "old");
        assert_eq!(read(&wal_of(&aside_of(&database))), "old log");
        assert!(!present(&wal_of(&database)).unwrap());
        assert!(!present(&shm_of(&database)).unwrap());
        assert!(swap_marked(&database).unwrap());
        finish_swap(&database).unwrap();
        assert!(!swap_marked(&database).unwrap());
        assert!(!present(&aside_of(&database)).unwrap());
        assert!(!present(&wal_of(&aside_of(&database))).unwrap());
        assert_eq!(
            settle_interrupted_swap(&database).unwrap(),
            Interrupted::Nothing
        );
    }

    #[test]
    fn a_failing_second_move_puts_the_old_database_and_its_log_back() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        write(&database, "old");
        write(&wal_of(&database), "old log");
        let missing = dir.path().join("gone.db");
        assert!(swap_in(&database, &missing, "note").is_err());
        assert_eq!(read(&database), "old");
        assert_eq!(read(&wal_of(&database)), "old log");
        assert!(!present(&aside_of(&database)).unwrap());
        assert!(!swap_marked(&database).unwrap());
    }

    #[test]
    fn swapping_back_brings_the_old_files_and_drops_the_new_ones() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        let staged = dir.path().join("restore.db");
        write(&database, "old");
        write(&wal_of(&database), "old log");
        write(&staged, "new");
        swap_in(&database, &staged, "note").unwrap();
        write(&wal_of(&database), "new log");
        swap_back(&database).unwrap();
        assert_eq!(read(&database), "old");
        assert_eq!(read(&wal_of(&database)), "old log");
        assert!(!swap_marked(&database).unwrap());
        assert!(!present(&aside_of(&database)).unwrap());
    }

    #[test]
    fn a_leftover_aside_without_a_marker_is_dropped_and_the_database_stays() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        write(&database, "live");
        write(&aside_of(&database), "stale");
        write(&wal_of(&aside_of(&database)), "stale log");
        assert_eq!(
            settle_interrupted_swap(&database).unwrap(),
            Interrupted::Leftover
        );
        assert_eq!(read(&database), "live");
        assert!(!present(&aside_of(&database)).unwrap());
        assert!(!present(&wal_of(&aside_of(&database))).unwrap());
    }

    #[test]
    fn a_crash_before_the_new_file_arrived_puts_the_old_one_back() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        write(&marker_of(&database), "from a crash");
        write(&aside_of(&database), "old");
        write(&wal_of(&aside_of(&database)), "old log");
        assert_eq!(
            settle_interrupted_swap(&database).unwrap(),
            Interrupted::PutBack {
                note: String::from("from a crash")
            }
        );
        assert_eq!(read(&database), "old");
        assert_eq!(read(&wal_of(&database)), "old log");
        assert!(!swap_marked(&database).unwrap());
    }

    #[test]
    fn a_crash_after_the_swap_leaves_the_decision_to_the_open() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        let staged = dir.path().join("restore.db");
        write(&database, "old");
        write(&staged, "new");
        swap_in(&database, &staged, "the note").unwrap();
        assert_eq!(
            settle_interrupted_swap(&database).unwrap(),
            Interrupted::Swapped {
                note: String::from("the note")
            }
        );
        assert_eq!(read(&database), "new");
        assert!(swap_marked(&database).unwrap());
    }

    #[test]
    fn keeping_the_old_file_moves_it_with_its_log_and_ends_the_swap() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        let staged = dir.path().join("restore.db");
        let kept = dir.path().join("nullradix.db.replaced");
        write(&database, "old");
        write(&wal_of(&database), "old log");
        write(&staged, "new");
        swap_in(&database, &staged, "note").unwrap();
        keep_aside(&database, &kept).unwrap();
        assert_eq!(read(&kept), "old");
        assert_eq!(read(&wal_of(&kept)), "old log");
        assert_eq!(read(&database), "new");
        assert!(!swap_marked(&database).unwrap());
        assert_eq!(
            settle_interrupted_swap(&database).unwrap(),
            Interrupted::Nothing
        );
    }

    #[test]
    fn a_marker_without_an_aside_means_the_old_database_never_moved() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        write(&database, "old");
        write(&marker_of(&database), "note");
        assert_eq!(
            settle_interrupted_swap(&database).unwrap(),
            Interrupted::PutBack {
                note: String::from("note")
            }
        );
        assert_eq!(read(&database), "old");
        assert!(!swap_marked(&database).unwrap());
    }
}
