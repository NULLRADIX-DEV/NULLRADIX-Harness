//! The file swap of a restore, guarded by a marker written before the first move.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Suffix of the replaced database while a restore swaps files.
const ASIDE: &str = "before-restore";
/// Suffix of the marker naming a swap under way.
const MARKER: &str = "restoring";
/// Suffix of a replaced database kept for good, as no backup of it exists.
const REPLACED: &str = "replaced";
/// First line of a marker whose old database is kept when the swap ends.
const KEEP: &str = "keep";
/// First line of a marker whose old database goes when the swap ends.
const DROP: &str = "drop";
/// First line of a marker of a swap into a place without a database.
const NEW: &str = "new";
/// Starts the first line of a marker whose old database is being kept at the path after it.
const KEPT: &str = "kept ";

pub(crate) fn beside(database: &Path, suffix: &str) -> PathBuf {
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
pub(crate) fn wal_of(path: &Path) -> PathBuf {
    with_suffix(path, "-wal")
}

/// The shared memory index of `path`; SQLite builds it again from the file and its log.
pub(crate) fn shm_of(path: &Path) -> PathBuf {
    with_suffix(path, "-shm")
}

fn aside_of(database: &Path) -> PathBuf {
    beside(database, ASIDE)
}

fn marker_of(database: &Path) -> PathBuf {
    beside(database, MARKER)
}

/// Renames with a few retries; a pool just closed may still hold the file for a moment.
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    nullradix_os::retry_transient(|| fs::rename(from, to))
}

pub(crate) fn remove_if_present(path: &Path) -> io::Result<()> {
    match nullradix_os::retry_transient(|| fs::remove_file(path)) {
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

/// Makes the renames in the folder of `path` durable; Windows journals them by itself.
#[cfg(unix)]
pub(crate) fn sync_folder(path: &Path) -> io::Result<()> {
    match path.parent() {
        Some(folder) => fs::File::open(folder)?.sync_all(),
        None => Ok(()),
    }
}

#[cfg(not(unix))]
#[allow(
    clippy::unnecessary_wraps,
    reason = "the same signature as the unix variant"
)]
pub(crate) const fn sync_folder(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// Moves the log of `from`, then `from`; a crash in between leaves only the log moved.
fn move_with_log(from: &Path, to: &Path) -> io::Result<()> {
    remove_if_present(&shm_of(from))?;
    if present(&wal_of(from))? {
        rename(&wal_of(from), &wal_of(to))?;
    }
    rename(from, to)?;
    sync_folder(to)
}

pub(crate) fn remove_with_sidecars(path: &Path) -> io::Result<()> {
    remove_if_present(&shm_of(path))?;
    remove_if_present(&wal_of(path))?;
    remove_if_present(path)
}

/// Brings the database aside back with its log; without one the database in place is the old one.
fn put_back(database: &Path) -> io::Result<()> {
    let aside = aside_of(database);
    if present(&aside)? {
        // a database in place next to one aside is the new one, with a log of its own
        if present(database)? {
            remove_with_sidecars(database)?;
        }
        return move_with_log(&aside, database);
    }
    if present(&wal_of(&aside))? {
        rename(&wal_of(&aside), &wal_of(database))?;
        sync_folder(database)?;
    }
    Ok(())
}

/// The first line of the marker of `database`; `None` without a marker.
fn mode_of(database: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(marker_of(database)) {
        Ok(text) => Ok(Some(text.lines().next().unwrap_or_default().to_owned())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Puts `staged` in place of `database` under a marker holding `note`; refused over an earlier one.
pub fn swap_in(database: &Path, staged: &Path, note: &str, keep_old: bool) -> io::Result<()> {
    let marker = marker_of(database);
    if present(&marker)? {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "{} names a swap that was not settled; start the daemon to settle it first",
                marker.display()
            ),
        ));
    }
    let aside = aside_of(database);
    // without a marker a file aside is a leftover of a finished swap
    remove_with_sidecars(&aside)?;
    let existed = present(database)?;
    let mode = match (existed, keep_old) {
        (false, _) => NEW,
        (true, true) => KEEP,
        (true, false) => DROP,
    };
    nullradix_os::write_private(&marker, format!("{mode}\n{note}").as_bytes())?;
    sync_folder(&marker)?;
    let moved = if existed {
        move_with_log(database, &aside)
    } else {
        // a log left without its database would be replayed over the restored one
        remove_with_sidecars(database)
    };
    let swapped = moved.and_then(|()| {
        rename(staged, database)?;
        sync_folder(database)
    });
    if let Err(error) = swapped {
        swap_back(database)?;
        return Err(error);
    }
    Ok(())
}

/// Whether the swap under way keeps the old database beside when it ends.
pub fn keeps_old(database: &Path) -> io::Result<bool> {
    Ok(mode_of(database)?.as_deref() == Some(KEEP))
}

/// Brings back what was there before: the old database, or no database at all.
pub fn swap_back(database: &Path) -> io::Result<()> {
    if mode_of(database)?.as_deref() == Some(NEW) {
        remove_with_sidecars(database)?;
        sync_folder(database)?;
    } else {
        put_back(database)?;
    }
    remove_if_present(&marker_of(database))
}

/// A `.replaced` name no earlier kept database has.
fn free_replaced(database: &Path) -> io::Result<PathBuf> {
    let first = beside(database, REPLACED);
    if !present(&first)? {
        return Ok(first);
    }
    let mut number = 2_u32;
    loop {
        let next = beside(database, &format!("{REPLACED}-{number}"));
        if !present(&next)? {
            return Ok(next);
        }
        number += 1;
    }
}

/// Ends the swap once the new database opened; returns where a kept old database now lies.
pub fn finish_swap(database: &Path) -> io::Result<Option<PathBuf>> {
    let marker = marker_of(database);
    let keep = mode_of(database)?.as_deref() == Some(KEEP);
    let aside = aside_of(database);
    if keep {
        let kept = free_replaced(database)?;
        // the marker names the place first: a crash during the move is finished at the start
        let note = note_of(&fs::read_to_string(&marker)?);
        let text = format!("{KEPT}{}\n{note}", kept.display());
        nullradix_os::write_private(&marker, text.as_bytes())?;
        return keep_at(database, &kept).map(Some);
    }
    // the marker goes first: a file aside without one is a leftover the next start drops
    remove_if_present(&marker)?;
    remove_with_sidecars(&aside)?;
    Ok(None)
}

/// Moves the old database to `kept`, then ends the swap.
fn keep_at(database: &Path, kept: &Path) -> io::Result<PathBuf> {
    let aside = aside_of(database);
    if present(&aside)? {
        move_with_log(&aside, kept)?;
    } else if present(&wal_of(&aside))? {
        rename(&wal_of(&aside), &wal_of(kept))?;
        sync_folder(kept)?;
    }
    remove_if_present(&marker_of(database))?;
    Ok(kept.to_path_buf())
}

/// What a swap left behind when the daemon starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Interrupted {
    Nothing,
    /// An old file of a finished swap was left aside and is removed now.
    Leftover,
    /// The swap stopped before the new file arrived; the old database, or none, is back.
    PutBack {
        note: String,
        /// No database was there before the swap.
        fresh: bool,
    },
    /// The new database is in place; opening it decides, then [`finish_swap`] or [`swap_back`].
    Swapped {
        note: String,
    },
    /// The swap had ended and was keeping the old database; that move is finished now.
    Kept {
        kept: PathBuf,
    },
}

fn note_of(text: &str) -> String {
    text.split_once('\n')
        .map_or_else(String::new, |(_, note)| note.to_owned())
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
    let text = fs::read_to_string(&marker)?;
    if let Some(kept) = text.lines().next().and_then(|line| line.strip_prefix(KEPT)) {
        return Ok(Interrupted::Kept {
            kept: keep_at(database, Path::new(kept))?,
        });
    }
    let note = note_of(&text);
    // without an old database the new one in place is all a swap leaves
    let fresh = text.lines().next() == Some(NEW);
    if present(database)? && (fresh || present(&aside)?) {
        return Ok(Interrupted::Swapped { note });
    }
    swap_back(database)?;
    Ok(Interrupted::PutBack { note, fresh })
}

/// Whether a swap is under way or was cut short; no new database may be created then.
pub fn swap_marked(database: &Path) -> io::Result<bool> {
    present(&marker_of(database))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swap_into_a_place_without_a_database_settles_as_swapped_and_keeps_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        let staged = dir.path().join("restore.db");
        write(&staged, "new");
        swap_in(&database, &staged, "note", true).unwrap();
        // the process died right after the rename
        assert_eq!(
            settle_interrupted_swap(&database).unwrap(),
            Interrupted::Swapped {
                note: String::from("note"),
            }
        );
        assert_eq!(read(&database), "new");
        assert_eq!(finish_swap(&database).unwrap(), None);
        assert_eq!(files(dir.path()), ["nullradix.db"]);
    }

    #[test]
    fn a_stray_log_never_reaches_a_database_restored_into_an_empty_place() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        let staged = dir.path().join("restore.db");
        write(&staged, "new");
        write(&wal_of(&database), "a log of a database long gone");
        write(&shm_of(&database), "index");
        swap_in(&database, &staged, "note", false).unwrap();
        assert!(!keeps_old(&database).unwrap());
        assert_eq!(read(&database), "new");
        assert!(!wal_of(&database).exists());
        assert!(!shm_of(&database).exists());
    }

    #[test]
    fn a_failed_open_after_a_swap_into_an_empty_place_leaves_it_empty() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        let staged = dir.path().join("restore.db");
        write(&staged, "new");
        swap_in(&database, &staged, "note", false).unwrap();
        write(&wal_of(&database), "new log");
        swap_back(&database).unwrap();
        assert_eq!(files(dir.path()), Vec::<String>::new());
    }

    fn write(path: &Path, text: &str) {
        fs::write(path, text).unwrap();
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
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
        swap_in(&database, &staged, "note", false).unwrap();
        assert_eq!(read(&database), "new");
        assert_eq!(read(&aside_of(&database)), "old");
        assert_eq!(read(&wal_of(&aside_of(&database))), "old log");
        assert!(!present(&wal_of(&database)).unwrap());
        assert!(!present(&shm_of(&database)).unwrap());
        assert!(swap_marked(&database).unwrap());
        assert_eq!(finish_swap(&database).unwrap(), None);
        assert_eq!(files(dir.path()), ["nullradix.db"]);
    }

    #[test]
    fn a_swap_refuses_to_start_over_an_unsettled_one() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        let staged = dir.path().join("restore.db");
        write(&database, "restored");
        write(&aside_of(&database), "the only old database");
        write(&marker_of(&database), "drop\nnote");
        write(&staged, "newer");
        let refused = swap_in(&database, &staged, "note", false).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(read(&aside_of(&database)), "the only old database");
        assert_eq!(read(&database), "restored");
        assert_eq!(read(&staged), "newer");
    }

    #[test]
    fn a_failing_second_move_puts_the_old_database_and_its_log_back() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        write(&database, "old");
        write(&wal_of(&database), "old log");
        let missing = dir.path().join("gone.db");
        assert!(swap_in(&database, &missing, "note", false).is_err());
        assert_eq!(read(&database), "old");
        assert_eq!(read(&wal_of(&database)), "old log");
        assert_eq!(files(dir.path()), ["nullradix.db", "nullradix.db-wal"]);
    }

    #[cfg(windows)]
    #[test]
    fn swapping_back_waits_for_a_handle_that_closes_a_moment_later() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        let staged = dir.path().join("restore.db");
        write(&database, "old");
        write(&staged, "new");
        swap_in(&database, &staged, "note", false).unwrap();
        // read and write sharing without delete sharing: the file cannot be removed meanwhile
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(&database)
            .unwrap();
        let closer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            drop(held);
        });
        swap_back(&database).unwrap();
        closer.join().unwrap();
        assert_eq!(read(&database), "old");
        assert_eq!(files(dir.path()), ["nullradix.db"]);
    }

    #[test]
    fn swapping_back_brings_the_old_files_and_drops_the_new_ones() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        let staged = dir.path().join("restore.db");
        write(&database, "old");
        write(&wal_of(&database), "old log");
        write(&staged, "new");
        swap_in(&database, &staged, "note", false).unwrap();
        write(&wal_of(&database), "new log");
        swap_back(&database).unwrap();
        assert_eq!(read(&database), "old");
        assert_eq!(read(&wal_of(&database)), "old log");
        assert_eq!(files(dir.path()), ["nullradix.db", "nullradix.db-wal"]);
    }

    #[test]
    fn a_crash_between_the_log_and_the_file_moves_brings_the_log_back() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        write(&database, "old");
        write(&marker_of(&database), "keep\nnote");
        write(&wal_of(&aside_of(&database)), "old log");
        assert!(matches!(
            settle_interrupted_swap(&database).unwrap(),
            Interrupted::PutBack { .. }
        ));
        assert_eq!(read(&database), "old");
        assert_eq!(read(&wal_of(&database)), "old log");
        assert_eq!(files(dir.path()), ["nullradix.db", "nullradix.db-wal"]);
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
        assert_eq!(files(dir.path()), ["nullradix.db"]);
    }

    #[test]
    fn a_crash_before_the_new_file_arrived_puts_the_old_one_back() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        write(&marker_of(&database), "drop\nfrom a crash");
        write(&aside_of(&database), "old");
        write(&wal_of(&aside_of(&database)), "old log");
        assert_eq!(
            settle_interrupted_swap(&database).unwrap(),
            Interrupted::PutBack {
                note: String::from("from a crash"),
                fresh: false,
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
        swap_in(&database, &staged, "the note", false).unwrap();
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
    fn a_kept_old_database_survives_a_crash_at_every_step() {
        // after the swap: settling finds it swapped, finishing keeps the old file
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        let staged = dir.path().join("restore.db");
        write(&database, "unopenable");
        write(&wal_of(&database), "its log");
        write(&staged, "new");
        swap_in(&database, &staged, "note", true).unwrap();
        assert!(matches!(
            settle_interrupted_swap(&database).unwrap(),
            Interrupted::Swapped { .. }
        ));
        let kept = finish_swap(&database).unwrap().unwrap();
        assert_eq!(read(&kept), "unopenable");
        assert_eq!(read(&wal_of(&kept)), "its log");
        assert_eq!(
            settle_interrupted_swap(&database).unwrap(),
            Interrupted::Nothing
        );
        // a crash while keeping, before or after the move: the start finishes it
        for moved in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let database = dir.path().join("nullradix.db");
            let kept = beside(&database, REPLACED);
            write(&database, "new");
            write(
                &marker_of(&database),
                &format!("{KEPT}{}\nnote", kept.display()),
            );
            let old = if moved {
                kept.clone()
            } else {
                aside_of(&database)
            };
            write(&old, "unopenable");
            assert_eq!(
                settle_interrupted_swap(&database).unwrap(),
                Interrupted::Kept { kept: kept.clone() }
            );
            assert_eq!(read(&kept), "unopenable");
            assert_eq!(read(&database), "new");
            assert!(!swap_marked(&database).unwrap());
        }
        // a crash before the move: the old file comes back
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        write(&marker_of(&database), "keep\nnote");
        write(&aside_of(&database), "unopenable");
        assert!(matches!(
            settle_interrupted_swap(&database).unwrap(),
            Interrupted::PutBack { .. }
        ));
        assert_eq!(read(&database), "unopenable");
    }

    #[test]
    fn keeping_never_replaces_an_earlier_kept_database() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        let earlier = beside(&database, REPLACED);
        write(&earlier, "first kept");
        for round in ["second", "third"] {
            let staged = dir.path().join("restore.db");
            write(&database, round);
            write(&staged, "new");
            swap_in(&database, &staged, "note", true).unwrap();
            finish_swap(&database).unwrap();
        }
        assert_eq!(read(&earlier), "first kept");
        assert_eq!(read(&beside(&database, "replaced-2")), "second");
        assert_eq!(read(&beside(&database, "replaced-3")), "third");
    }

    #[test]
    fn a_marker_without_an_aside_means_the_old_database_never_moved() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("nullradix.db");
        write(&database, "old");
        write(&marker_of(&database), "drop\nnote");
        assert_eq!(
            settle_interrupted_swap(&database).unwrap(),
            Interrupted::PutBack {
                note: String::from("note"),
                fresh: false,
            }
        );
        assert_eq!(read(&database), "old");
        assert!(!swap_marked(&database).unwrap());
    }
}
